//! Ponte entre a interface (HTML/TS) e o núcleo. Toda chamada que espera rede ou processo roda em
//! uma thread própria, para a janela nunca travar.

use crate::{
    app::App,
    discord, proton, tunnel,
    util::{self, log},
    wireguard,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex,
    },
    time::Duration,
};
use tauri::{
    utils::config::Color, AppHandle, Emitter, LogicalSize, Manager, PhysicalSize, State, WebviewUrl,
    WebviewWindow, WebviewWindowBuilder, Window,
};

type R<T> = Result<T, String>;

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        activate,
        deactivate,
        restart_bypass,
        restore_internet,
        get_status,
        get_version,
        get_startup,
        set_startup,
        get_compact_window,
        set_compact_window,
        resize_window,
        window_action,
        set_theme,
        show_message,
        open_external,
        get_discord_clients,
        set_discord_client,
        get_vpn_mode,
        set_vpn_mode,
        get_wg_conf_name,
        import_wg_conf,
        import_wg_conf_file,
        test_wg_conf,
        get_proton_settings,
        set_proton_settings,
        check_proton_session,
        get_proton_plan,
        login_proton,
        logout_proton,
        optimize_proton_route,
        discover_proton_routes,
        select_proton_route,
        cancel_proton_optimization,
        start_log_watch,
        stop_log_watch,
        get_diagnostic,
        save_report,
        open_log_folder,
        set_dev_log_window
    ]
}

/// Executa fora da thread da interface.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    f: impl FnOnce(&AppHandle, &App) -> T + Send + 'static,
) -> R<T> {
    tauri::async_runtime::spawn_blocking(move || f(&app, &app.state::<App>()))
        .await
        .map_err(|_| "Falha interna. Veja o log.".to_string())
}

// -------------------------------------------------------------- bypass

#[tauri::command]
async fn activate(app: AppHandle) -> R<()> {
    blocking(app, |app, s| s.activate(app)).await?
}

#[tauri::command]
async fn deactivate(app: AppHandle) -> R<()> {
    blocking(app, |app, s| s.deactivate(app, true)).await?
}

#[tauri::command]
async fn restart_bypass(app: AppHandle) -> R<Value> {
    let result = blocking(app, |app, s| s.deactivate(app, false).and_then(|_| s.activate(app))).await?;
    Ok(match result {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    })
}

#[tauri::command]
async fn restore_internet(app: AppHandle) -> R<Value> {
    blocking(app, |app, s| {
        if let Err(e) = s.restore_network(app) {
            return json!({ "ok": false, "error": e });
        }
        match tunnel::public_exit(false) {
            Some(_) => json!({ "ok": true, "dnsOk": true, "httpsOk": true }),
            None => json!({ "ok": false, "error": "a rede foi restaurada, mas a internet ainda não responde" }),
        }
    })
    .await
}

#[tauri::command]
async fn get_status(app: AppHandle) -> R<&'static str> {
    blocking(app, |_, s| s.status()).await
}

pub fn toggle_from_tray(app: AppHandle) {
    std::thread::spawn(move || {
        let s = app.state::<App>();
        let result = if s.active() { s.deactivate(&app, true) } else { s.activate(&app) };
        if let Err(e) = result {
            message(&e);
        }
    });
}

// ---------------------------------------------------- app e preferências

#[tauri::command]
fn get_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[tauri::command]
fn get_startup() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(util::APP_NAME))
        .is_ok()
}

#[tauri::command]
fn set_startup(enabled: bool) -> Value {
    let change = || -> std::io::Result<()> {
        let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).create_subkey(RUN_KEY)?;
        if enabled {
            let exe = std::env::current_exe()?;
            return key.set_value(util::APP_NAME, &format!("\"{}\" --hidden", exe.display()));
        }
        match key.delete_value(util::APP_NAME) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    };
    match change() {
        Ok(()) => json!({ "success": true }),
        Err(e) => json!({ "success": false, "error": e.to_string() }),
    }
}

/// Quem usava o exe solto e passou a usar o instalado: "Iniciar com o Windows" abre o atual.
pub fn refresh_startup() {
    if !cfg!(debug_assertions) && get_startup() {
        set_startup(true);
    }
}

fn message(text: &str) {
    rfd::MessageDialog::new().set_title(util::APP_NAME).set_description(text).show();
}

#[tauri::command]
async fn show_message(app: AppHandle, text: String) -> R<()> {
    blocking(app, move |_, _| message(&text)).await
}

#[tauri::command]
fn open_external(url: String) -> R<()> {
    discord::open_url(&url)
}

#[tauri::command]
async fn get_discord_clients(app: AppHandle) -> R<Value> {
    blocking(app, |_, s| {
        let installed: Vec<Value> =
            discord::find_installs().into_iter().map(|i| json!({ "flavour": i.id, "label": i.label })).collect();
        json!({ "preferred": s.settings().discord_client, "installed": installed })
    })
    .await
}

#[tauri::command]
fn set_discord_client(state: State<App>, client: String) -> R<String> {
    if state.engaged() {
        return Err("Desative o bypass antes de trocar de cliente.".into());
    }
    Ok(state.update(|s| s.discord_client = client)?.discord_client)
}

// -------------------------------------------------------------- avisos

/// Avisa por todos os meios que não roubam o foco: notificação do Windows e faixa na janela.
pub fn notify(app: &AppHandle, text: &str) {
    log("aviso", text);
    let _ = app.emit("app-notice", text);
    balloon(app, text);
}

/// Andamento na janela. A interface mostra como neutro o texto que termina em reticências.
pub fn progress(app: &AppHandle, text: &str) {
    let _ = app.emit("app-notice", text);
}

pub fn clear_notice(app: &AppHandle) {
    let _ = app.emit("app-notice", "");
}

pub fn tray_state(app: &AppHandle, active: bool) {
    if let Some(tray) = app.tray_by_id("tray") {
        let state = if active { "bypass ativo" } else { "bypass desligado" };
        let _ = tray.set_tooltip(Some(format!("PhoenixLiveBypass: {state}")));
    }
}

/// Janela que será dona do pedido de permissão, se estiver visível.
pub fn main_hwnd(app: &AppHandle) -> Option<isize> {
    let w = app.get_webview_window("main").filter(|w| w.is_visible().unwrap_or(false))?;
    w.hwnd().ok().map(|h| h.0 as isize)
}

/// Notificação pela bandeja. Funciona com o exe solto; a API de notificações nova exige instalador.
fn balloon(app: &AppHandle, text: &str) {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::HWND,
            System::LibraryLoader::GetModuleHandleW,
            UI::{Shell::*, WindowsAndMessaging::LoadIconW},
        },
    };
    let Some(owner) = app.get_webview_window("main").and_then(|w| w.hwnd().ok()).map(|h| h.0 as isize) else {
        return;
    };
    let text = text.to_string();
    std::thread::spawn(move || unsafe {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: HWND(owner as _),
            uID: 0x504C,
            uFlags: NIF_ICON | NIF_INFO,
            dwInfoFlags: NIIF_USER,
            ..Default::default()
        };
        // 32512 é o ícone que o tauri-build põe no exe.
        if let Ok(module) = GetModuleHandleW(None) {
            data.hIcon = LoadIconW(Some(module.into()), PCWSTR(32512 as _)).unwrap_or_default();
        }
        let fill = |to: &mut [u16], s: &str| {
            let units: Vec<u16> = s.encode_utf16().take(to.len() - 1).collect();
            to[..units.len()].copy_from_slice(&units);
        };
        fill(&mut data.szInfoTitle, util::APP_NAME);
        fill(&mut data.szInfo, &text);
        let _ = Shell_NotifyIconW(NIM_ADD, &data);
        std::thread::sleep(Duration::from_secs(12));
        let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    });
}

// -------------------------------------------------------------- janela

const WIDTH: f64 = 720.0;
const COMPACT_WIDTH: f64 = 360.0;
const MIN_HEIGHT: f64 = 420.0;

/// A altura acompanha o conteúdo até a pessoa redimensionar a janela à mão.
#[derive(Default)]
pub struct WindowSize {
    last_set: Mutex<Option<f64>>,
    user_sized: AtomicBool,
}

fn fit(app: &AppHandle, height: f64) {
    let Some(w) = app.get_webview_window("main") else { return };
    let width = if app.state::<App>().settings().compact_window { COMPACT_WIDTH } else { WIDTH };
    let max = w
        .current_monitor()
        .ok()
        .flatten()
        .map(|m| m.size().to_logical::<f64>(m.scale_factor()).height - 60.0)
        .unwrap_or(900.0);
    let height = height.clamp(MIN_HEIGHT, max.max(MIN_HEIGHT));
    *app.state::<WindowSize>().last_set.lock().unwrap_or_else(|e| e.into_inner()) = Some(height);
    let _ = w.set_size(LogicalSize::new(width, height));
}

pub fn note_resize(window: &Window, size: PhysicalSize<u32>) {
    let state = window.state::<WindowSize>();
    let height = size.to_logical::<f64>(window.scale_factor().unwrap_or(1.0)).height;
    let last = *state.last_set.lock().unwrap_or_else(|e| e.into_inner());
    if height > 1.0 && last.is_some_and(|h| (h - height).abs() > 3.0) {
        state.user_sized.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
fn resize_window(app: AppHandle, height: f64) {
    if height.is_finite() && !app.state::<WindowSize>().user_sized.load(Ordering::Relaxed) {
        fit(&app, height);
    }
}

#[tauri::command]
fn get_compact_window(state: State<App>) -> bool {
    state.settings().compact_window
}

#[tauri::command]
fn set_compact_window(app: AppHandle, state: State<App>, enabled: bool) -> R<bool> {
    state.update(|s| s.compact_window = enabled)?;
    app.state::<WindowSize>().user_sized.store(false, Ordering::Relaxed);
    setup_window(&app);
    Ok(enabled)
}

pub fn setup_window(app: &AppHandle) {
    let Some(w) = app.get_webview_window("main") else { return };
    let compact = app.state::<App>().settings().compact_window;
    let min_width = if compact { COMPACT_WIDTH } else { 480.0 };
    let _ = w.set_min_size(Some(LogicalSize::new(min_width, MIN_HEIGHT)));
    let _ = w.set_resizable(!compact);
    fit(app, 560.0);
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[tauri::command]
fn window_action(window: WebviewWindow, action: String) -> R<()> {
    match action.as_str() {
        "minimize" => window.minimize(),
        "maximize" if !window.is_resizable().unwrap_or(false) => Ok(()),
        "maximize" if window.is_maximized().unwrap_or(false) => window.unmaximize(),
        "maximize" => window.maximize(),
        "close" => window.close(),
        _ => Ok(()),
    }
    .map_err(|e| e.to_string())
}

#[tauri::command]
fn set_theme(window: WebviewWindow, theme: String) {
    let light = theme == "light";
    let _ = window.set_theme(Some(if light { tauri::Theme::Light } else { tauri::Theme::Dark }));
    let color = if light { Color(247, 246, 243, 255) } else { Color(15, 15, 18, 255) };
    let _ = window.set_background_color(Some(color));
}

// ---------------------------------------------------- perfil WireGuard

#[tauri::command]
fn get_vpn_mode(state: State<App>) -> String {
    state.settings().vpn_mode
}

#[tauri::command]
fn set_vpn_mode(state: State<App>, mode: String) -> R<String> {
    if !matches!(mode.as_str(), "proton" | "custom") {
        return Err("Modo desconhecido.".into());
    }
    if state.engaged() && state.settings().vpn_mode != mode {
        return Err("Desative o bypass antes de trocar o método de conexão.".into());
    }
    Ok(state.update(|s| s.vpn_mode = mode)?.vpn_mode)
}

#[tauri::command]
fn get_wg_conf_name(state: State<App>) -> String {
    let s = state.settings();
    if s.vpn_mode == "custom" {
        return if state.custom_conf().is_ok() { s.wg_conf_name } else { String::new() };
    }
    match s.last_server {
        Some(r) if r.ping_ms > 0 => format!("{} ({}ms)", r.server, r.ping_ms),
        Some(r) => r.server,
        None => String::new(),
    }
}

fn import(s: &App, path: &Path) -> Value {
    if s.engaged() {
        return json!({ "success": false, "error": "Desative o bypass antes de trocar o arquivo." });
    }
    match s.import_conf(path) {
        Ok(name) => json!({ "success": true, "fileName": name }),
        Err(e) => json!({ "success": false, "error": e }),
    }
}

#[tauri::command]
async fn import_wg_conf(app: AppHandle) -> R<Value> {
    blocking(app, |_, s| {
        let dialog = rfd::FileDialog::new().add_filter("WireGuard", &["conf"]).set_title("Importar WireGuard");
        dialog.pick_file().map_or(Value::Null, |path| import(s, &path))
    })
    .await
}

#[tauri::command]
async fn import_wg_conf_file(app: AppHandle, path: PathBuf) -> R<Value> {
    blocking(app, move |_, s| import(s, &path)).await
}

#[tauri::command]
async fn test_wg_conf(app: AppHandle) -> R<Value> {
    blocking(app, |_, s| {
        let profile = match s.custom_conf().and_then(|c| wireguard::parse(&c)) {
            Ok(p) => p,
            Err(e) => return json!({ "ok": false, "error": e }),
        };
        let Some(ip) = wireguard::resolve(&profile.endpoint) else {
            return json!({ "ok": false, "error": "O endereço do servidor não foi encontrado." });
        };
        let active = s.active();
        let exit = if active { tunnel::probe() } else { None };
        json!({
            "ok": true,
            "active": active,
            "endpoint": profile.endpoint,
            "resolvedIp": ip.to_string(),
            "address": profile.address,
            "dns": profile.dns,
            "exitInfo": exit.map(|e| json!({ "ip": e.ip, "country": e.country })),
        })
    })
    .await
}

// -------------------------------------------------------------- Proton

#[tauri::command]
async fn get_proton_settings(app: AppHandle) -> R<Value> {
    blocking(app, |_, s| {
        let c = s.settings();
        let username = proton::load_session().map(|s| s.username).unwrap_or_default();
        let logged = !username.is_empty();
        json!({
            "vpnMode": c.vpn_mode,
            "username": username,
            "country": "",
            "freeOnly": false,
            "autoPing": true,
            "autoFailover": c.auto_failover,
            "avoidFreeMexico": c.avoid_free_mexico,
            "routePreference": if c.route_preference == "manual" { "manual" } else { "auto" },
            "profileReady": logged && c.last_server.is_some(),
            "routePreferencePrompt": logged && c.route_preference.is_empty() && !c.route_prompted,
            "lastServer": c.last_server,
        })
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProtonChange {
    auto_failover: Option<bool>,
    avoid_free_mexico: Option<bool>,
    route_preference: Option<String>,
    route_preference_prompted: Option<bool>,
}

#[tauri::command]
fn set_proton_settings(state: State<App>, settings: ProtonChange) -> R<bool> {
    if settings.avoid_free_mexico.is_some() {
        state.forget_measurement();
    }
    state.update(|s| {
        s.auto_failover = settings.auto_failover.unwrap_or(s.auto_failover);
        s.avoid_free_mexico = settings.avoid_free_mexico.unwrap_or(s.avoid_free_mexico);
        s.route_prompted = settings.route_preference_prompted.unwrap_or(s.route_prompted);
        if let Some(v) = settings.route_preference.filter(|v| v == "auto" || v == "manual") {
            s.route_preference = v;
            s.route_prompted = true;
        }
    })?;
    Ok(true)
}

#[tauri::command]
async fn check_proton_session(app: AppHandle) -> R<Value> {
    blocking(app, |_, _| match proton::plan() {
        Ok(_) => json!({ "valid": true, "username": proton::load_session().map(|s| s.username) }),
        Err(e) => json!({ "valid": false, "code": e.code, "retryable": e.retryable(), "error": e.message }),
    })
    .await
}

#[tauri::command]
async fn get_proton_plan(app: AppHandle) -> R<Value> {
    blocking(app, |_, _| match proton::plan() {
        Ok(p) => json!({
            "success": true,
            "status": if p.max_tier > 0 { "premium" } else { "free" },
            "maxTier": p.max_tier,
            "planName": p.plan_name,
            "planTitle": p.plan_title,
        }),
        Err(e) => json!({ "success": false, "status": "unknown", "error": e.message }),
    })
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Login {
    username: String,
    password: String,
    two_factor_code: Option<String>,
}

fn login_failed(code: &str, text: &str, retryable: bool) -> Value {
    log("proton", format!("login recusado: {code}"));
    json!({ "success": false, "code": code, "error": text, "message": text, "retryable": retryable })
}

#[tauri::command]
async fn login_proton(app: AppHandle, payload: Login) -> R<Value> {
    blocking(app, move |app, s| {
        let code = payload.two_factor_code.as_deref();
        let mut captcha = proton::Captcha::default();
        for attempt in 0..3 {
            let error = match proton::login(&payload.username, &payload.password, code, &mut captcha) {
                Ok(()) => {
                    s.forget_measurement();
                    return json!({ "success": true });
                }
                Err(e) => e,
            };
            let Some(challenge) = &error.captcha_token else {
                return login_failed(error.code, &error.message, error.retryable());
            };
            let _ = app.emit("proton-captcha-status", if attempt == 0 { "opening" } else { "retrying" });
            match solve_captcha(app, challenge) {
                Ok(answer) => captcha.answer(&error, answer),
                Err((code, text)) => return login_failed(code, &text, false),
            }
            let _ = app.emit("proton-captcha-status", "verifying");
        }
        login_failed("CAPTCHA_INVALID", "A Proton recusou a verificação três vezes. Tente mais tarde.", false)
    })
    .await
}

/// Endereço que nunca é aberto: a navegação até ele é interceptada e cancelada aqui dentro.
const CAPTCHA_DONE_HOST: &str = "captcha-done.invalid";
const CAPTCHA_SCRIPT: &str = r#"
window.addEventListener('message', (event) => {
  try {
    const origin = new URL(event.origin);
    if (origin.protocol !== 'https:' || !/(^|\.)proton\.me$/.test(origin.hostname)) return;
    const data = typeof event.data === 'string' ? JSON.parse(event.data) : event.data;
    if (!data || (data.type !== 'pm_captcha' && data.type !== 'proton_captcha')) return;
    if (typeof data.token !== 'string') return;
    location.href = 'https://captcha-done.invalid/?t=' + encodeURIComponent(data.token);
  } catch {}
});"#;

/// Abre a página oficial de CAPTCHA da Proton em uma janela sem acesso aos comandos do app.
fn solve_captcha(app: &AppHandle, challenge: &str) -> Result<String, (&'static str, String)> {
    let fail = |e: String| ("CAPTCHA_REQUIRED", format!("Não foi possível abrir a verificação: {e}"));
    let page = format!("{}/core/v4/captcha", proton::API);
    let url = url::Url::parse_with_params(&page, [("Token", challenge)]).map_err(|e| fail(e.to_string()))?;
    let (tx, rx) = mpsc::channel::<Option<String>>();
    let closed = tx.clone();
    let expected = challenge.to_string();
    let window = WebviewWindowBuilder::new(app, "captcha", WebviewUrl::External(url))
        .title("Verificação da Proton")
        .inner_size(440.0, 620.0)
        .center()
        .initialization_script(CAPTCHA_SCRIPT)
        .on_navigation(move |to| {
            let host = to.host_str().unwrap_or("");
            if host == CAPTCHA_DONE_HOST {
                let token = to.query_pairs().find(|(k, _)| k == "t").map(|(_, v)| v.into_owned());
                if let Some(token) = token.filter(|t| proton::valid_captcha(&expected, t)) {
                    let _ = tx.send(Some(token));
                }
                return false;
            }
            to.scheme() == "https" && (host == "proton.me" || host.ends_with(".proton.me"))
        })
        .build()
        .map_err(|e| fail(e.to_string()))?;
    window.on_window_event(move |e| {
        if matches!(e, tauri::WindowEvent::Destroyed) {
            let _ = closed.send(None);
        }
    });
    let answer = rx.recv_timeout(Duration::from_secs(120));
    let _ = window.destroy();
    match answer {
        Ok(Some(token)) => Ok(token),
        Ok(None) => Err(("CAPTCHA_CANCELLED", "A verificação foi fechada antes de terminar.".into())),
        Err(_) => Err(("TIMEOUT", "A verificação demorou demais. Tente de novo.".into())),
    }
}

#[tauri::command]
async fn logout_proton(app: AppHandle) -> R<bool> {
    blocking(app, |app, s| {
        if s.engaged() && s.settings().vpn_mode == "proton" {
            s.deactivate(app, true)?;
        }
        proton::logout();
        s.forget_account()?;
        Ok(true)
    })
    .await?
}

#[tauri::command]
async fn optimize_proton_route(app: AppHandle, request_id: String) -> R<Value> {
    blocking(app, move |app, s| match s.optimize_now(app, &request_id) {
        Ok(r) => json!({
            "success": true, "server": r.server, "country": r.country, "city": r.city,
            "tier": r.tier, "load": r.load, "score": r.score, "pingMs": r.ping_ms,
        }),
        Err(e) => json!({ "success": false, "cancelled": s.cancel.load(Ordering::Relaxed), "error": e }),
    })
    .await
}

#[tauri::command]
async fn discover_proton_routes(app: AppHandle, request_id: String) -> R<Value> {
    blocking(app, move |_, s| match s.recent_routes() {
        Ok(routes) => json!({ "success": true, "measurementId": request_id, "routes": routes }),
        Err(e) => json!({ "success": false, "error": e }),
    })
    .await
}

#[tauri::command]
async fn select_proton_route(app: AppHandle, server: String) -> R<Value> {
    blocking(app, move |_, s| match s.select(&server) {
        Ok(r) => json!({ "success": true, "manual": true, "server": r.server, "pingMs": r.ping_ms }),
        Err(e) => json!({ "success": false, "error": e }),
    })
    .await
}

#[tauri::command]
fn cancel_proton_optimization(state: State<App>) -> bool {
    state.cancel.store(true, Ordering::Relaxed);
    true
}

// ---------------------------------------------------- log e diagnóstico

#[tauri::command]
fn start_log_watch(app: AppHandle, state: State<App>) -> Value {
    let path = util::log_path();
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let mut seen = size(&path);
    let _ = app.emit_to("logs", "log-chunk", util::tail(&path, 32 * 1024));
    if !state.log_watch.swap(true, Ordering::Relaxed) {
        let (app, path) = (app.clone(), path.clone());
        std::thread::spawn(move || {
            while app.state::<App>().log_watch.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(500));
                let now = size(&path);
                if now < seen {
                    seen = 0; // o arquivo girou
                }
                if now > seen {
                    let _ = app.emit_to("logs", "log-chunk", util::tail(&path, now - seen));
                    seen = now;
                }
            }
        });
    }
    json!({ "path": path })
}

#[tauri::command]
fn stop_log_watch(state: State<App>) -> bool {
    state.log_watch.store(false, Ordering::Relaxed);
    true
}

fn diagnostic(s: &App, note: &str, with_log: bool) -> String {
    let c = s.settings();
    let install = discord::current(&c.discord_client);
    let mut text = format!(
        "PhoenixLiveBypass {}\nStatus: {}\nDiscord: {}\nEscopo: {}\nWireSock: {}\nModo: {}\nRota: {}\n",
        env!("CARGO_PKG_VERSION"),
        s.status(),
        install.as_ref().map_or("não encontrado", |i| &i.label),
        install.as_ref().map_or("-", |i| &i.scope),
        tunnel::find_client().map_or("não encontrado".into(), |p| p.display().to_string()),
        c.vpn_mode,
        c.last_server.map_or("-".into(), |r| format!("{} ({} ms)", r.server, r.ping_ms)),
    );
    if !note.trim().is_empty() {
        text += &format!("\nRelato:\n{}\n", note.trim());
    }
    if with_log {
        text += &format!("\nLog:\n{}", util::tail(&util::log_path(), 24 * 1024));
    }
    util::redact(&text)
}

#[tauri::command]
async fn get_diagnostic(app: AppHandle, note: String) -> R<Value> {
    blocking(app, move |_, s| json!({ "text": diagnostic(s, &note, true), "logPath": util::log_path() })).await
}

/// Salva o relato em um arquivo. Nada é enviado: quem decide para onde vai é a pessoa.
#[tauri::command]
async fn save_report(app: AppHandle, title: String, description: String, include_logs: bool) -> R<String> {
    blocking(app, move |_, s| {
        let note = format!("{}\n\n{}", title.trim(), description.trim());
        let name = format!("relato-{}.txt", chrono::Local::now().format("%Y%m%d-%H%M%S"));
        std::fs::write(util::log_dir().join(&name), diagnostic(s, &note, include_logs)).map_err(|e| e.to_string())?;
        open_log_folder()?;
        Ok(name)
    })
    .await?
}

#[tauri::command]
fn open_log_folder() -> R<String> {
    let dir = util::log_dir().display().to_string();
    discord::shell_open(&dir)?;
    Ok(dir)
}

#[tauri::command]
async fn set_dev_log_window(app: AppHandle, open: bool) -> R<bool> {
    if let Some(w) = app.get_webview_window("logs") {
        if open { w.set_focus() } else { w.close() }.map_err(|e| e.to_string())?;
    } else if open {
        WebviewWindowBuilder::new(&app, "logs", WebviewUrl::App("logs.html".into()))
            .title("PhoenixLiveBypass: Logs")
            .inner_size(520.0, 560.0)
            .min_inner_size(420.0, 360.0)
            .decorations(false)
            .background_color(Color(15, 15, 18, 255))
            .build()
            .map_err(|e| e.to_string())?;
    }
    Ok(open)
}

pub fn logs_closed(app: &AppHandle) {
    app.state::<App>().log_watch.store(false, Ordering::Relaxed);
    let _ = app.emit("dev-log-window-closed", ());
}
