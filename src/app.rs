//! Estado do app e operações: ativar, desativar, escolher rota e vigiar o túnel.

use crate::{
    commands,
    discord::{self, Install},
    proton,
    routes::{self, Route},
    tunnel::{self, Exit, Health, RouteError, Tunnel},
    util::{data_dir, log, write_atomic, SavedRoute, Settings},
    wireguard, wiresock,
};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

/// Um túnel no ar e o Discord para o qual ele foi feito. O alvo não muda até desativar, mesmo que
/// outro Discord seja aberto nesse meio-tempo.
#[derive(Clone)]
struct Active {
    tunnel: Arc<Tunnel>,
    install: Install,
    /// Servidor do `.conf` importado, resolvido uma vez (no modo Proton vale o da rota em uso).
    host: Option<String>,
}

#[derive(Default)]
struct Measured {
    at: Option<Instant>,
    /// Da melhor rota para a pior.
    routes: Vec<Route>,
}

#[derive(Default)]
pub struct App {
    settings: Mutex<Settings>,
    active: Mutex<Option<Active>>,
    /// Uma operação por vez: ativar, desativar, trocar de rota.
    busy: Mutex<()>,
    connecting: AtomicBool,
    /// Saída do PC fora do túnel, na última vez em que foi medida.
    direct: Mutex<Option<Exit>>,
    measured: Mutex<Measured>,
    /// Cancela a medição de ping.
    pub cancel: AtomicBool,
    /// O app está saindo: interrompe a ativação em andamento.
    abort: AtomicBool,
    pub log_watch: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type R<T> = Result<T, String>;

const MEASURE_TTL: Duration = Duration::from_secs(60);

impl App {
    pub fn new() -> Self {
        Self { settings: Mutex::new(Settings::load()), ..Default::default() }
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> R<Settings> {
        let mut s = lock(&self.settings);
        change(&mut s);
        s.save()?;
        Ok(s.clone())
    }

    fn current(&self) -> Option<Active> {
        lock(&self.active).clone()
    }

    pub fn active(&self) -> bool {
        self.current().is_some_and(|a| a.tunnel.check().is_ok())
    }

    /// Túnel ligado ou sendo ligado: não dá para trocar de modo, de cliente nem de arquivo.
    pub fn engaged(&self) -> bool {
        self.connecting.load(Ordering::SeqCst) || self.active()
    }

    pub fn status(&self) -> &'static str {
        if self.connecting.load(Ordering::SeqCst) {
            "CONNECTING"
        } else if self.active() {
            "ACTIVE"
        } else if discord::current(&self.settings().discord_client).is_none() {
            "NOT_FOUND"
        } else {
            "INACTIVE"
        }
    }

    fn exclusive(&self) -> R<MutexGuard<'_, ()>> {
        self.busy.try_lock().map_err(|_| "Outra operação está em andamento. Aguarde.".to_string())
    }

    // ------------------------------------------------------ perfis

    fn custom_path() -> PathBuf {
        data_dir().join("custom-profile.bin")
    }

    pub fn import_conf(&self, path: &std::path::Path) -> R<String> {
        if fs::metadata(path).map_err(|e| e.to_string())?.len() > 64 * 1024 {
            return Err("O arquivo é grande demais para ser um perfil WireGuard.".into());
        }
        let text = fs::read_to_string(path).map_err(|_| "Não foi possível ler o arquivo.")?;
        wireguard::parse(&text)?;
        // O perfil tem uma chave privada: fica cifrado para este usuário do Windows.
        let sealed = proton::dpapi(text.as_bytes(), true).ok_or("Não foi possível guardar o perfil.")?;
        write_atomic(&Self::custom_path(), &sealed).map_err(|e| e.to_string())?;
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        self.update(|s| s.wg_conf_name = name.clone())?;
        Ok(name)
    }

    pub fn custom_conf(&self) -> R<String> {
        let sealed = fs::read(Self::custom_path()).map_err(|_| "Importe um arquivo WireGuard (.conf) primeiro.")?;
        let text = proton::dpapi(&sealed, false).ok_or("O perfil salvo não pôde ser lido. Importe-o de novo.")?;
        String::from_utf8(text).map_err(|_| "O perfil salvo está danificado. Importe-o de novo.".into())
    }

    /// Perfil pronto para o WireSock: o Discord e a nossa sonda dentro do túnel, mais nada.
    fn profile(&self, install: &Install, route: Option<&SavedRoute>) -> R<String> {
        let conf = match route {
            Some(r) => {
                let key = proton::ensure_certificate(false).map_err(|e| e.message)?;
                proton::wireguard_conf(&key, &r.public_key, &r.entry_ip)
            }
            None => self.custom_conf()?,
        };
        let probe = format!("{}\\", tunnel::probe_dir().display());
        wireguard::for_wiresock(&conf, &[install.scope.clone(), probe])
    }

    // ---------------------------------------------- ativar/desativar

    pub fn activate(&self, app: &AppHandle) -> R<()> {
        let _guard = self.exclusive()?;
        self.activate_locked(app)
    }

    fn activate_locked(&self, app: &AppHandle) -> R<()> {
        if self.active() {
            self.connecting.store(false, Ordering::SeqCst);
            return Ok(());
        }
        self.connecting.store(true, Ordering::SeqCst);
        let _ = app.emit("refresh-status", ());
        let result = self.activate_inner(app);
        self.connecting.store(false, Ordering::SeqCst);
        match &result {
            Ok(()) => commands::clear_notice(app),
            Err(e) => log("ativar", format!("falhou: {e}")),
        }
        commands::tray_state(app, self.active());
        let _ = app.emit("refresh-status", ());
        result
    }

    fn activate_inner(&self, app: &AppHandle) -> R<()> {
        let settings = self.settings();
        let install = discord::current(&settings.discord_client).ok_or("Discord não encontrado neste computador.")?;
        log("ativar", format!("{} em {}", install.label, install.scope));
        let ready = wiresock::ensure(commands::main_hwnd(app), || {
            commands::progress(app, "Instalando o WireSock, que faz o túnel. Aceite o pedido do Windows…");
        });
        commands::clear_notice(app);
        ready?;

        let (route, host) = if settings.vpn_mode == "proton" {
            if settings.last_server.is_none() {
                self.optimize(app, "")?;
            }
            (Some(self.settings().last_server.ok_or("Nenhuma rota Proton disponível.")?), None)
        } else {
            let endpoint = wireguard::parse(&self.custom_conf()?)?.endpoint;
            let ip = wireguard::resolve(&endpoint).ok_or("O endereço do servidor do .conf não foi encontrado.")?;
            (None, Some(ip.to_string()))
        };

        let before = tunnel::public_exit(false);
        let profile = self.profile(&install, route.as_ref())?;
        let tunnel = Arc::new(Tunnel::start(&profile, commands::main_hwnd(app))?);
        // Até `close` o Discord não é tocado: se a rota não serve, ele continua como estava.
        // Qualquer erro daqui em diante passa por um único `stop`.
        let ready = self.establish(&tunnel, &install, route, before.as_ref()).and_then(|_| discord::close(&install));
        if let Err(e) = ready {
            tunnel.stop();
            return Err(e);
        }
        *lock(&self.direct) = before;
        *lock(&self.active) = Some(Active { tunnel, install: install.clone(), host });
        if let Err(e) = self.update(|s| s.bypass_enabled = true) {
            log("ativar", e);
        }
        discord::launch(&install, true)
    }

    /// Prova a rota inicial e, no modo automático, tenta outras antes de desistir.
    fn establish(
        &self,
        tunnel: &Tunnel,
        install: &Install,
        first: Option<SavedRoute>,
        before: Option<&Exit>,
    ) -> R<()> {
        let proton = first.is_some();
        let automatic = first.as_ref().is_some_and(|r| !r.manual);
        let mut tried: Vec<String> = first.iter().map(|r| r.server.clone()).collect();
        let mut queue = VecDeque::from([first.clone()]);
        if automatic {
            queue.extend(self.alternatives(&tried).into_iter().take(2).map(Some));
        }
        let (mut started, mut measured, mut renewed, mut silent) = (false, false, false, true);
        loop {
            let mut last = String::new();
            while let Some(route) = queue.pop_front() {
                if started {
                    tunnel.switch(&self.profile(install, route.as_ref())?)?;
                }
                let limit = Duration::from_secs(if started { 12 } else { 20 });
                started = true;
                match tunnel::verify(tunnel, before, limit, &self.abort) {
                    Ok(_) => {
                        if let Some(r) = route {
                            self.update(|s| s.last_server = Some(r))?;
                        }
                        return Ok(());
                    }
                    Err(RouteError { fatal: true, message, .. }) => return Err(message),
                    Err(e) => {
                        silent &= e.silent;
                        last = e.message;
                        tried.extend(route.map(|r| r.server));
                    }
                }
            }
            // Depois de reabrir o app a lista está vazia: mede antes de dizer que não há saída.
            if automatic && !measured {
                measured = true;
                if self.measure(|_| {}).is_ok() {
                    queue.extend(self.alternatives(&tried).into_iter().take(3).map(Some));
                    if !queue.is_empty() {
                        continue;
                    }
                }
            }
            // Todas mudas com a internet boa: o certificado pode ter sido removido no painel da Proton.
            if proton && silent && !renewed && tunnel::public_exit(false).is_some() {
                renewed = true;
                log("proton", "nenhuma rota respondeu; renovando o certificado");
                if proton::ensure_certificate(true).is_ok() {
                    queue.push_back(first.clone());
                    continue;
                }
            }
            return Err(match (proton, automatic, silent) {
                (true, _, true) => format!("{last} Se continuar, saia da conta Proton e entre de novo."),
                (true, false, _) => format!("{last} Escolha outra rota ou use Otimizar rota."),
                _ => last,
            });
        }
    }

    /// `forget`: a pessoa não quer mais o bypass, então ele não volta com o Windows.
    pub fn deactivate(&self, app: &AppHandle, forget: bool) -> R<()> {
        let _guard = self.exclusive()?;
        if forget {
            self.update(|s| s.bypass_enabled = false)?;
        }
        let result = self.stop_active(true, true);
        commands::clear_notice(app);
        commands::tray_state(app, false);
        let _ = app.emit("tunnel-stats", Value::Null);
        let _ = app.emit("refresh-status", ());
        result
    }

    /// Para o túnel. Com `reopen`, reinicia o Discord se ele estava aberto, para as conexões
    /// antigas não ficarem penduradas.
    fn stop_active(&self, reopen: bool, wait: bool) -> R<()> {
        let Some(active) = lock(&self.active).take() else { return Ok(()) };
        let stopped = active.tunnel.stop();
        if reopen && discord::is_running(&active.install) {
            discord::close(&active.install)?;
            discord::launch(&active.install, wait)?;
        }
        if stopped {
            Ok(())
        } else {
            Err("O WireSock não confirmou a parada. Se a internet falhar, use Restaurar internet.".into())
        }
    }

    /// Só o túnel, sem reabrir o Discord: a rede ainda vai ser reparada.
    pub fn restore_network(&self, app: &AppHandle) -> R<()> {
        let _guard = self.exclusive()?;
        self.update(|s| s.bypass_enabled = false)?;
        let _ = self.stop_active(false, false);
        commands::tray_state(app, false);
        tunnel::network_restore(commands::main_hwnd(app))
    }

    /// "Sair" da bandeja. Preserva a intenção: o bypass volta com o Windows se estava ligado.
    pub fn shutdown(&self) {
        self.abort.store(true, Ordering::SeqCst);
        self.cancel.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(20);
        let guard = loop {
            match self.busy.try_lock() {
                Ok(g) => break Some(g),
                Err(_) if Instant::now() > deadline => break None,
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        let _ = self.stop_active(true, false);
        drop(guard);
    }

    /// Aberto pelo Windows com o bypass ligado da última vez: religa, uma única tentativa.
    pub fn restore_on_boot(app: AppHandle) {
        let state = app.state::<App>();
        if !state.settings().bypass_enabled {
            return;
        }
        // Já conta como conectando, para a tela não começar a otimizar ao mesmo tempo.
        state.connecting.store(true, Ordering::SeqCst);
        let app = app.clone();
        std::thread::spawn(move || {
            let state = app.state::<App>();
            let deadline = Instant::now() + Duration::from_secs(120);
            while tunnel::public_exit(false).is_none() {
                if Instant::now() > deadline {
                    state.connecting.store(false, Ordering::SeqCst);
                    commands::notify(&app, "Sem internet: o bypass não foi ligado. Abra o app e clique em Ativar.");
                    let _ = app.emit("refresh-status", ());
                    return;
                }
                std::thread::sleep(Duration::from_secs(5));
            }
            commands::notify(&app, "Religando o bypass. Se o Windows pedir permissão, aceite.");
            let guard = lock(&state.busy);
            let result = state.activate_locked(&app);
            drop(guard);
            if let Err(e) = result {
                commands::notify(&app, &format!("O bypass não foi ligado. {e}"));
            }
        });
    }

    // ------------------------------------------------------- rotas

    fn alternatives(&self, tried: &[String]) -> Vec<SavedRoute> {
        lock(&self.measured)
            .routes
            .iter()
            .filter(|r| r.ping_ms > 0 && !tried.contains(&r.server))
            .map(|r| SavedRoute::from_route(r, false))
            .collect()
    }

    /// Esquece a medição (mudou a conta ou um filtro).
    pub fn forget_measurement(&self) {
        *lock(&self.measured) = Measured::default();
    }

    pub fn forget_account(&self) -> R<()> {
        self.forget_measurement();
        self.update(|s| s.last_server = None).map(|_| ())
    }

    /// A medição de agora há pouco, se houver; senão, mede.
    pub fn recent_routes(&self) -> R<Vec<Route>> {
        {
            let m = lock(&self.measured);
            if m.at.is_some_and(|t| t.elapsed() < MEASURE_TTL) {
                return Ok(m.routes.clone());
            }
        }
        self.measure(|_| {})
    }

    /// Baixa o catálogo, mede o ping e guarda a lista ordenada.
    fn measure(&self, mut progress: impl FnMut(Value)) -> R<Vec<Route>> {
        self.cancel.store(false, Ordering::SeqCst);
        let tier = proton::plan().map_err(|e| e.message)?.max_tier;
        let catalog = proton::logicals().map_err(|e| e.message)?;
        let mut list = routes::shortlist(routes::eligible(&catalog, tier, self.settings().avoid_free_mexico));
        if list.is_empty() {
            return Err("A Proton não ofereceu nenhum servidor para esta conta agora.".into());
        }
        let total = list.len();
        progress(json!({ "phase": "ping", "total": total, "tested": 0, "succeeded": 0 }));
        let mut ok = 0;
        routes::measure(&mut list, &self.cancel, |tested, total, r| {
            ok += (r.ping_ms > 0) as usize;
            let mut event = serde_json::to_value(r).unwrap_or_default();
            event["phase"] = json!("ping");
            event["total"] = json!(total);
            event["tested"] = json!(tested);
            event["succeeded"] = json!(ok);
            event["status"] = json!(if r.ping_ms > 0 { "success" } else { "failed" });
            progress(event);
        });
        self.check_cancel()?;
        let routes = routes::rank(list, tier > 0);
        *lock(&self.measured) = Measured { at: Some(Instant::now()), routes: routes.clone() };
        Ok(routes)
    }

    fn check_cancel(&self) -> R<()> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err("Medição cancelada.".into());
        }
        Ok(())
    }

    /// Mede e adota a melhor rota. Com o túnel ligado, troca sem fechar o Discord.
    fn optimize(&self, app: &AppHandle, request: &str) -> R<SavedRoute> {
        let list = self.measure(|mut e| {
            e["requestId"] = json!(request);
            let _ = app.emit("proton-optimization-progress", e);
        })?;
        let in_use = self.active().then(|| self.settings().last_server).flatten();
        let mut last = "Nenhuma rota respondeu.".to_string();
        for r in list.iter().filter(|r| r.ping_ms > 0).take(3) {
            self.check_cancel()?;
            let route = SavedRoute::from_route(r, false);
            // A melhor já está em uso e funciona: trocar só derrubaria a chamada.
            let same = in_use.as_ref().is_some_and(|c| c.server == route.server && c.entry_ip == route.entry_ip);
            if same && tunnel::healthy(tunnel::probe().as_ref(), lock(&self.direct).as_ref()) {
                self.update(|s| s.last_server = Some(route.clone()))?;
                return Ok(route);
            }
            match self.adopt(route) {
                Ok(saved) => return Ok(saved),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    pub fn optimize_now(&self, app: &AppHandle, request: &str) -> R<SavedRoute> {
        let _guard = self.exclusive()?;
        self.optimize(app, request)
    }

    pub fn select(&self, server: &str) -> R<SavedRoute> {
        let _guard = self.exclusive()?;
        let route = lock(&self.measured)
            .routes
            .iter()
            .find(|r| r.server == server)
            .map(|r| SavedRoute::from_route(r, true))
            .ok_or("A medição expirou. Meça as rotas de novo.")?;
        let route = self.adopt(route)?;
        // Escolher à mão é uma preferência: sem isto, a próxima abertura trocaria a rota.
        self.update(|s| {
            s.route_preference = "manual".into();
            s.route_prompted = true;
        })?;
        Ok(route)
    }

    /// Passa a usar `route`. Com o túnel ligado, troca agora, prova a rota e volta atrás se falhar.
    fn adopt(&self, route: SavedRoute) -> R<SavedRoute> {
        let settings = self.settings();
        if let Some(active) = self.current().filter(|_| settings.vpn_mode == "proton") {
            // Túnel morto não pode virar "rota trocada".
            active.tunnel.check()?;
            // O IP de casa pode ter mudado desde a ativação.
            let outside = tunnel::public_exit(false);
            active.tunnel.switch(&self.profile(&active.install, Some(&route))?)?;
            if let Err(e) = tunnel::verify(&active.tunnel, outside.as_ref(), Duration::from_secs(15), &self.abort) {
                if let (false, Some(old)) = (e.fatal, &settings.last_server) {
                    active.tunnel.switch(&self.profile(&active.install, Some(old))?)?;
                }
                return Err(e.message);
            }
            if outside.is_some() {
                *lock(&self.direct) = outside;
            }
        }
        self.update(|s| s.last_server = Some(route.clone()))?;
        log("rota", format!("em uso: {}", route.server));
        Ok(route)
    }

    // --------------------------------------------------- vigilância

    /// Roda até o app fechar: mostra o ping, avisa se o túnel cair e troca a rota que parou.
    pub fn watch(app: AppHandle) {
        let state = app.state::<App>();
        let mut dog = Watchdog::default();
        let mut next_probe: Option<Instant> = None;
        loop {
            std::thread::sleep(Duration::from_secs(3));
            let Some(active) = state.current() else {
                (dog, next_probe) = (Watchdog::default(), None);
                continue;
            };
            if let Err(why) = active.tunnel.check() {
                state.buried(&app, &why);
                continue;
            }
            let settings = state.settings();
            let proton = settings.vpn_mode == "proton";
            let host = if proton { settings.last_server.map(|r| r.entry_ip) } else { active.host };
            let ping = host.and_then(|h| routes::ping(&h));
            let _ = app.emit(
                "tunnel-stats",
                json!({ "downMbps": null, "upMbps": null, "receivedBytes": null, "sentBytes": null, "pingMs": ping }),
            );
            let due = *next_probe.get_or_insert_with(|| Instant::now() + Duration::from_secs(30));
            if Instant::now() < due {
                continue;
            }
            next_probe = None;
            let direct = lock(&state.direct).clone();
            let health = tunnel::check_health(direct.as_ref());
            if health == Health::Good {
                commands::clear_notice(&app);
            }
            if !dog.step(health) {
                continue;
            }
            if proton && settings.auto_failover && state.failover(&app) {
                continue;
            }
            if !std::mem::replace(&mut dog.alerted, true) {
                commands::notify(&app, "A rota parou de responder e o Discord pode ficar sem conexão. Use Otimizar rota ou desative o bypass.");
            }
        }
    }

    /// O túnel morreu sozinho: limpa o perfil do disco e avisa.
    fn buried(&self, app: &AppHandle, why: &str) {
        let Ok(_guard) = self.busy.try_lock() else { return };
        if let Some(a) = lock(&self.active).take() {
            a.tunnel.stop();
        }
        log("tunel", why);
        commands::tray_state(app, false);
        let _ = app.emit("tunnel-stats", Value::Null);
        let _ = app.emit("refresh-status", ());
        commands::notify(app, &format!("{why} O Discord voltou para a internet normal. Ative o bypass de novo."));
    }

    fn failover(&self, app: &AppHandle) -> bool {
        let Ok(_guard) = self.exclusive() else { return true };
        let current = self.settings().last_server.map(|r| r.server).unwrap_or_default();
        log("rota", format!("{current} parou de responder; procurando outra"));
        let _ = self.recent_routes();
        for r in self.alternatives(&[current]).into_iter().take(5) {
            if self.abort.load(Ordering::SeqCst) {
                return true;
            }
            if self.adopt(r).is_ok() {
                let _ = app.emit("proton-route-changed", ());
                return true;
            }
        }
        false
    }
}

/// Decide quando uma rota está mesmo morta. A espera dobra a cada tentativa, para uma falha longa
/// não ficar derrubando a chamada.
#[derive(Default)]
struct Watchdog {
    failures: u32,
    attempts: u32,
    alerted: bool,
}

impl Watchdog {
    /// `true` = hora de agir.
    fn step(&mut self, health: Health) -> bool {
        match health {
            Health::Good => *self = Self::default(),
            Health::Unknown => self.failures = 0,
            Health::Dead => {
                self.failures += 1;
                if self.failures >= 3 << self.attempts.min(4) {
                    self.failures = 0;
                    self.attempts += 1;
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(server: &str) -> Route {
        Route {
            server: server.into(),
            country: "US".into(),
            city: String::new(),
            tier: "Free".into(),
            load: 1,
            score: 1.0,
            ping_ms: 100,
            entry_ip: "1.1.1.1".into(),
            public_key: String::new(),
        }
    }

    fn app_with(routes: Vec<Route>) -> App {
        let app = App::default();
        *lock(&app.settings) = Settings::default();
        *lock(&app.measured) = Measured { at: Some(Instant::now()), routes };
        app
    }

    #[test]
    fn dead_tunnel_is_never_reported_as_a_route_change() {
        let app = app_with(vec![route("US#1")]);
        let install = Install {
            id: "x".into(),
            label: "x".into(),
            scope: r"C:\a\b\".into(),
            launch: PathBuf::new(),
            phoenix: true,
        };
        *lock(&app.active) = Some(Active { tunnel: Arc::new(Tunnel::dead()), install, host: None });
        assert!(!app.active());
        assert!(app.select("US#1").is_err());
        assert!(app.settings().last_server.is_none());
        assert_eq!(app.settings().route_preference, "");
    }

    #[test]
    fn choosing_a_route_by_hand_sticks() {
        let app = app_with(vec![route("US#1")]);
        app.select("US#1").unwrap();
        let s = app.settings();
        assert!(s.last_server.unwrap().manual);
        assert_eq!((s.route_preference.as_str(), s.route_prompted), ("manual", true));
        assert!(app.select("US#404").is_err());
    }

    #[test]
    fn measurement_is_reused_only_while_fresh() {
        let app = app_with(vec![route("US#1")]);
        assert_eq!(app.recent_routes().unwrap().len(), 1);
        app.forget_measurement();
        assert!(app.alternatives(&[]).is_empty());
        assert!(lock(&app.measured).at.is_none());
    }

    #[test]
    fn opening_a_second_instance_keeps_the_profile_of_the_first() {
        let dir = data_dir().join("run");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("tunnel-0.conf"), "x").unwrap();
        let _second = App::new();
        assert!(dir.join("tunnel-0.conf").exists());
        tunnel::clear_profiles(&dir);
        assert!(!dir.join("tunnel-0.conf").exists());
    }

    #[test]
    fn watchdog_waits_longer_each_time_and_forgives() {
        let mut d = Watchdog::default();
        let acts = |d: &mut Watchdog, n: usize| (0..n).filter(|_| d.step(Health::Dead)).count();
        assert_eq!(acts(&mut d, 2), 0);
        assert!(!d.step(Health::Unknown), "sem internet não conta como rota morta");
        assert_eq!(acts(&mut d, 2), 0);
        assert_eq!(acts(&mut d, 1), 1);
        assert_eq!(acts(&mut d, 5), 0);
        assert_eq!(acts(&mut d, 1), 1);
        d.step(Health::Good);
        assert_eq!(acts(&mut d, 3), 1);
    }
}
