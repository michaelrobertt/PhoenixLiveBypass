//! Escolha de rota: filtra o catálogo, mede o ping direto e ordena.

use crate::proton::Logical;
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY,
};

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub server: String,
    pub country: String,
    pub city: String,
    pub tier: String,
    pub load: i64,
    pub score: f64,
    /// 0 = sem resposta ao ping.
    pub ping_ms: u32,
    #[serde(skip)]
    pub entry_ip: String,
    #[serde(skip)]
    pub public_key: String,
}

const SECURE_CORE_OR_TOR: i64 = 1 | 2;
/// Países perto do Brasil, em que a rota costuma ser estável apesar de poucos ms a mais.
const NEIGHBOURS: &[&str] = &["AR", "CL", "CO", "PE", "UY", "PY", "BO", "EC"];
const NEIGHBOUR_MARGIN_MS: u32 = 12;

/// Servidores utilizáveis pela conta. O Brasil fica de fora: é o bloqueio que queremos contornar.
pub fn eligible(catalog: &[Logical], max_tier: i64, avoid_mexico: bool) -> Vec<Route> {
    let mut out: Vec<Route> = catalog
        .iter()
        .filter(|l| {
            l.status == 1
                && l.features & SECURE_CORE_OR_TOR == 0
                && l.tier <= max_tier.max(0)
                && l.exit_country != "BR"
                && !(avoid_mexico && max_tier <= 0 && l.exit_country == "MX")
        })
        .filter_map(|l| {
            let p = l.servers.iter().find(|p| {
                p.status == 1
                    && p.entry_ip.parse::<Ipv4Addr>().is_ok()
                    && p.public_key.as_deref().is_some_and(|k| !k.is_empty())
                    && p.services_down_reason.as_deref().unwrap_or("").trim().is_empty()
            })?;
            Some(Route {
                server: l.name.clone(),
                country: l.exit_country.clone(),
                city: l.city.clone().or_else(|| l.region.clone()).unwrap_or_default(),
                tier: if l.tier == 0 { "Free" } else { "Plus" }.into(),
                load: l.load,
                score: l.score,
                ping_ms: 0,
                entry_ip: p.entry_ip.clone(),
                public_key: p.public_key.clone().unwrap_or_default(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.load.cmp(&b.load).then(a.server.cmp(&b.server)));
    out
}

/// Os dois menos cheios de cada cidade. Medir o catálogo todo levaria minutos.
pub fn shortlist(routes: Vec<Route>) -> Vec<Route> {
    let mut per_place: HashMap<(String, String), usize> = HashMap::new();
    routes
        .into_iter()
        .filter(|r| {
            let n = per_place.entry((r.country.clone(), r.city.clone())).or_default();
            *n += 1;
            *n <= 2
        })
        .collect()
}

/// Quem responde vem antes de quem não responde; depois, menor ping. Servidor lotado perde pontos:
/// é o que mais trava transmissão em conta grátis.
pub fn rank(mut routes: Vec<Route>, premium: bool) -> Vec<Route> {
    let best = routes.iter().map(|r| r.ping_ms).filter(|p| *p > 0).min().unwrap_or(0);
    let cost = |r: &Route| -> f64 {
        if r.ping_ms == 0 {
            return 10_000.0 + r.load as f64;
        }
        let near = premium
            && NEIGHBOURS.contains(&r.country.as_str())
            && r.ping_ms <= best + NEIGHBOUR_MARGIN_MS;
        let ping = if near { best } else { r.ping_ms } as f64;
        // Até 70% de carga a fila do servidor quase não aparece; daí para cima cresce rápido.
        ping + (r.load as f64 - 70.0).max(0.0) * 4.0
    };
    routes.sort_by(|a, b| {
        cost(a)
            .total_cmp(&cost(b))
            .then(a.load.cmp(&b.load))
            .then(a.score.total_cmp(&b.score))
            .then(a.server.cmp(&b.server))
    });
    routes
}

fn icmp(ip: Ipv4Addr, timeout: Duration) -> Option<u32> {
    unsafe {
        let h = IcmpCreateFile().ok()?;
        let payload = [0u8; 32];
        let mut reply = [0u8; size_of::<ICMP_ECHO_REPLY>() + 64];
        let n = IcmpSendEcho(
            h,
            u32::from_ne_bytes(ip.octets()),
            payload.as_ptr() as _,
            payload.len() as u16,
            None,
            reply.as_mut_ptr() as _,
            reply.len() as u32,
            timeout.as_millis() as u32,
        );
        let _ = IcmpCloseHandle(h);
        let r = std::ptr::read_unaligned(reply.as_ptr() as *const ICMP_ECHO_REPLY);
        (n > 0 && r.Status == 0).then_some(r.RoundTripTime.max(1))
    }
}

/// Latência direta em ms: ICMP e, se bloqueado, o tempo de abrir uma conexão TCP.
pub fn ping(ip: &str) -> Option<u32> {
    let ip: Ipv4Addr = ip.parse().ok()?;
    let timeout = Duration::from_millis(600);
    icmp(ip, timeout).or_else(|| {
        let start = Instant::now();
        TcpStream::connect_timeout(&SocketAddr::from((ip, 443)), timeout).ok()?;
        Some((start.elapsed().as_millis() as u32).max(1))
    })
}

/// Mede todos em paralelo. `progress(medidos, total, rota)` roda na thread de quem chamou.
pub fn measure(routes: &mut [Route], cancel: &AtomicBool, mut progress: impl FnMut(usize, usize, &Route)) {
    let ips: Vec<String> =
        routes.iter().map(|r| r.entry_ip.clone()).collect::<HashSet<_>>().into_iter().collect();
    let next = AtomicUsize::new(0);
    let deadline = Instant::now() + Duration::from_secs(18);
    let total = routes.len();
    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..ips.len().min(32) {
            let (tx, ips, next) = (tx.clone(), &ips, &next);
            scope.spawn(move || {
                while let Some(ip) = ips.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if cancel.load(Ordering::Relaxed) || Instant::now() > deadline {
                        break;
                    }
                    let _ = tx.send((ip.as_str(), ping(ip)));
                }
            });
        }
        drop(tx);
        let mut done = 0;
        for (ip, ms) in rx {
            for r in routes.iter_mut().filter(|r| r.entry_ip == ip) {
                r.ping_ms = ms.unwrap_or(0);
                done += 1;
                progress(done, total, r);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proton::Physical;

    fn logical(name: &str, country: &str, tier: i64, load: i64) -> Logical {
        Logical {
            name: name.into(),
            exit_country: country.into(),
            city: Some("X".into()),
            tier,
            load,
            status: 1,
            servers: vec![Physical {
                entry_ip: "1.1.1.1".into(),
                status: 1,
                public_key: Some("k".into()),
                services_down_reason: None,
            }],
            ..Default::default()
        }
    }

    fn route(name: &str, country: &str, ping_ms: u32, load: i64) -> Route {
        Route {
            server: name.into(),
            country: country.into(),
            city: String::new(),
            tier: "Free".into(),
            load,
            score: 1.0,
            ping_ms,
            entry_ip: String::new(),
            public_key: String::new(),
        }
    }

    fn names(r: &[Route]) -> Vec<&str> {
        r.iter().map(|r| r.server.as_str()).collect()
    }

    #[test]
    fn filters_what_the_account_cannot_use() {
        let mut off = logical("off", "US", 0, 1);
        off.status = 0;
        let mut tor = logical("tor", "US", 0, 1);
        tor.features = 2;
        let mut down = logical("down", "US", 0, 1);
        down.servers[0].services_down_reason = Some("manutenção".into());
        let all = [
            logical("US", "US", 0, 5),
            logical("BR", "BR", 0, 1),
            logical("MX", "MX", 0, 9),
            logical("PLUS", "US", 2, 1),
            off,
            tor,
            down,
        ];
        assert_eq!(names(&eligible(&all, 0, false)), ["US", "MX"]);
        assert_eq!(names(&eligible(&all, 0, true)), ["US"]);
        assert_eq!(names(&eligible(&all, 2, true)), ["PLUS", "US", "MX"]);
    }

    #[test]
    fn ranking_prefers_ping_but_avoids_full_servers() {
        let r = rank(
            vec![route("lento", "US", 150, 10), route("mudo", "US", 0, 1), route("rapido", "US", 110, 40)],
            false,
        );
        assert_eq!(names(&r), ["rapido", "lento", "mudo"]);
        let r = rank(vec![route("lotado", "US", 110, 99), route("folgado", "US", 130, 30)], false);
        assert_eq!(names(&r), ["folgado", "lotado"]);
    }

    #[test]
    fn neighbours_win_only_near_ties_and_only_on_paid_plans() {
        let near = || vec![route("US", "US", 100, 5), route("AR", "AR", 108, 4)];
        assert_eq!(rank(near(), true)[0].server, "AR");
        assert_eq!(rank(near(), false)[0].server, "US");
        let far = vec![route("US", "US", 100, 5), route("AR", "AR", 140, 4)];
        assert_eq!(rank(far, true)[0].server, "US");
    }

    #[test]
    fn local_ping_works() {
        assert!(ping("127.0.0.1").is_some());
    }
}
