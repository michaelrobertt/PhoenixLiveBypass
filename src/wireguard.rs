//! Leitura, validação e saneamento de perfis WireGuard.

use base64::{engine::general_purpose::STANDARD, Engine};
use std::net::{IpAddr, ToSocketAddrs};

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Profile {
    pub private_key: String,
    pub address: String,
    pub dns: String,
    pub public_key: String,
    pub endpoint: String,
}

fn valid_key(key: &str) -> bool {
    STANDARD.decode(key).is_ok_and(|k| k.len() == 32)
}

fn key_value(line: &str) -> Option<(String, &str)> {
    let line = line.trim();
    let line = line.strip_prefix("#@ws:").unwrap_or(line);
    if line.starts_with('#') || line.starts_with(';') {
        return None;
    }
    let (k, v) = line.split_once('=')?;
    Some((k.trim().to_lowercase(), v.trim()))
}

fn section(line: &str) -> Option<String> {
    let line = line.trim();
    Some(line.strip_prefix('[')?.strip_suffix(']')?.trim().to_lowercase())
}

/// Um `.conf` de cliente: um [Interface] e exatamente um [Peer] com Endpoint.
pub fn parse(text: &str) -> Result<Profile, String> {
    let mut p = Profile::default();
    let (mut current, mut interfaces, mut peers) = (String::new(), 0, 0);
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some(name) = section(line) {
            match name.as_str() {
                "interface" => interfaces += 1,
                "peer" => peers += 1,
                _ => {}
            }
            current = name;
            continue;
        }
        let Some((key, value)) = key_value(line) else { continue };
        match (current.as_str(), key.as_str()) {
            ("interface", "privatekey") => p.private_key = value.into(),
            ("interface", "address") => p.address = value.into(),
            ("interface", "dns") => p.dns = value.into(),
            ("peer", "publickey") => p.public_key = value.into(),
            ("peer", "endpoint") => p.endpoint = value.into(),
            _ => {}
        }
    }
    if interfaces != 1 || peers != 1 {
        return Err("O arquivo precisa ter uma seção [Interface] e uma seção [Peer].".into());
    }
    if !valid_key(&p.private_key) {
        return Err("PrivateKey ausente ou inválida.".into());
    }
    if !valid_key(&p.public_key) {
        return Err("PublicKey do [Peer] ausente ou inválida.".into());
    }
    if p.address.is_empty() {
        return Err("Address ausente na seção [Interface].".into());
    }
    split_endpoint(&p.endpoint).ok_or("Endpoint ausente ou inválido (esperado servidor:porta).")?;
    Ok(p)
}

pub fn split_endpoint(endpoint: &str) -> Option<(String, u16)> {
    let (host, port) = endpoint.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']);
    let port: u16 = port.parse().ok()?;
    (!host.is_empty() && port != 0).then(|| (host.to_string(), port))
}

pub fn resolve(endpoint: &str) -> Option<IpAddr> {
    let (host, port) = split_endpoint(endpoint)?;
    (host.as_str(), port).to_socket_addrs().ok()?.next().map(|a| a.ip())
}

/// Alcance aceitável do túnel: caminho completo de um `.exe`, ou de uma pasta com pelo menos dois
/// níveis. O WireSock casa por "contém", então `\\` ou `C:\\` pegariam o computador inteiro.
fn valid_scope(s: &str) -> bool {
    let b = s.as_bytes();
    let absolute = b.len() > 3 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\";
    if !absolute || s.contains([',', '\r', '\n', '*', '?', '"', '/']) {
        return false;
    }
    let folder = s.ends_with('\\');
    let parts: Vec<&str> = s[3..].trim_end_matches('\\').split('\\').collect();
    let clean = parts.iter().all(|p| !p.is_empty() && *p != "." && *p != "..");
    clean && if folder { parts.len() >= 2 } else { s.to_lowercase().ends_with(".exe") }
}

/// Diretivas que sobrevivem. Lista positiva: o cliente WireSock roda como administrador, então
/// qualquer coisa que execute comandos (PostUp...) ou mude o alcance do túnel fica de fora, mesmo
/// as que ainda não existem hoje.
const INTERFACE_KEYS: &[&str] = &["privatekey", "address", "mtu", "listenport",
    "jc", "jmin", "jmax", "s1", "s2", "h1", "h2", "h3", "h4"];
const PEER_KEYS: &[&str] = &["publickey", "presharedkey", "allowedips", "endpoint", "persistentkeepalive"];

/// O perfil entregue ao WireSock: sem DNS (o do Windows continua valendo para o resto do PC), sem
/// scripts e com um único AllowedApps dentro de [Peer]. Fora de [Peer] o WireSock ignora a linha e
/// põe o computador INTEIRO na VPN, por isso a função falha em vez de devolver um perfil sem ela.
pub fn for_wiresock(text: &str, scopes: &[String]) -> Result<String, String> {
    parse(text)?;
    if scopes.is_empty() {
        return Err("Nenhum Discord para colocar no túnel.".into());
    }
    for s in scopes {
        if !valid_scope(s) {
            return Err(format!("O WireSock não aceita este caminho: {s}"));
        }
    }
    let (mut interface, mut peer, mut current) = (Vec::new(), Vec::new(), String::new());
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some(name) = section(line) {
            current = name;
            continue;
        }
        // Comentários (inclusive `#@ws:`) não passam: o WireSock interpreta alguns deles.
        if line.trim_start().starts_with('#') {
            continue;
        }
        let Some((key, _)) = key_value(line) else { continue };
        match current.as_str() {
            "interface" if INTERFACE_KEYS.contains(&key.as_str()) => interface.push(line.trim()),
            "peer" if PEER_KEYS.contains(&key.as_str()) => peer.push(line.trim()),
            _ => {}
        }
    }
    let allowed = format!("#@ws:AllowedApps = {}", scopes.join(", "));
    Ok(format!(
        "[Interface]\r\n{}\r\n\r\n[Peer]\r\n{}\r\n{allowed}\r\n",
        interface.join("\r\n"),
        peer.join("\r\n")
    ))
}

/// Conferência do processo elevado: o arquivo tem de ser exatamente algo que `for_wiresock` gera.
pub fn is_sanitized(text: &str) -> bool {
    let Some(allowed) = text.lines().find_map(|l| l.strip_prefix("#@ws:AllowedApps = ")) else {
        return false;
    };
    let scopes: Vec<String> = allowed.split(", ").map(str::to_string).collect();
    for_wiresock(text, &scopes).is_ok_and(|again| again == text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "dQL3GTtbIcz8OhVTFpYTQd+//OcqOYg6LAFOfel2VBw=";

    fn conf(extra_interface: &str, extra_peer: &str) -> String {
        format!("# cabeçalho\n[Interface]\nPrivateKey = {KEY}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n{extra_interface}\n[Peer]\nPublicKey = {KEY}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = 194.180.34.2:51820\n{extra_peer}")
    }
    fn scope() -> Vec<String> {
        vec![r"C:\Users\José\AppData\Local\Discord\".into()]
    }

    #[test]
    fn allowed_apps_lands_inside_peer_exactly_once() {
        let out = for_wiresock(&conf("AllowedApps = chrome", "AllowedApps = steam\n#@ws:AllowedApps = x"), &scope()).unwrap();
        assert_eq!(out.matches("AllowedApps").count(), 1);
        assert!(out.find("AllowedApps").unwrap() > out.find("[Peer]").unwrap());
        assert!(out.contains(r"C:\Users\José\AppData\Local\Discord\"));
    }

    #[test]
    fn scripts_dns_and_unknown_directives_never_reach_the_elevated_client() {
        let evil = "PostUp = calc.exe\npreup=calc\n#@ws:PostUp = calc\nTable = off\nFutureHook = calc";
        let out = for_wiresock(&conf(evil, "PostDown = calc"), &scope()).unwrap();
        for bad in ["calc", "DNS", "Table", "FutureHook"] {
            assert!(!out.contains(bad), "{bad} passou:\n{out}");
        }
    }

    #[test]
    fn refuses_to_build_a_whole_computer_tunnel() {
        assert!(for_wiresock(&conf("", ""), &[]).is_err());
        assert!(for_wiresock(&conf("", ""), &["Discord".into()]).is_err()); // nome solto casa com qualquer app
        for bad in [r"\", r"C:\", r"C:\Users\", r"Discord\app\", r"C:\a\..\", r"C:\a\b,c\", r"C:\a\\b\", r"C:\a\b"] {
            assert!(for_wiresock(&conf("", ""), &[bad.into()]).is_err(), "{bad}");
        }
        assert!(for_wiresock(&conf("", ""), &[r"D:\discord-phoenix.exe".into()]).is_ok());
    }

    #[test]
    fn elevated_check_accepts_only_our_own_output() {
        let good = for_wiresock(&conf("", "PersistentKeepalive = 10"), &scope()).unwrap();
        assert!(is_sanitized(&good));
        assert!(!is_sanitized(&good.replace("[Peer]", "PostUp = calc\r\n[Peer]")));
        assert!(!is_sanitized(&good.replace("#@ws:AllowedApps", "#AllowedApps")));
        assert!(!is_sanitized(&conf("", "")));
    }

    #[test]
    fn rejects_broken_files() {
        assert!(parse("").is_err());
        assert!(parse(&conf("", "").replace(":51820", "")).is_err());
        assert!(parse(&conf("", "").replace(KEY, "curta")).is_err());
        assert!(parse(&(conf("", "") + "\n[Peer]\n")).is_err());
        assert_eq!(split_endpoint("[2a07::1]:51820"), Some(("2a07::1".into(), 51820)));
    }
}
