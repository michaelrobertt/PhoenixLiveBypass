#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! PhoenixLiveBypass: devolve o Go Live e a câmera no Discord Phoenix usando um túnel WireGuard
//! que só o Discord atravessa. Porta em Rust do GoLiveBypass (GPL-3.0).
//!
//! O mesmo executável tem quatro papéis, escolhidos pelo primeiro argumento:
//! interface (padrão), `--tunnel-worker` e `--network-restore` (elevados) e `--route-probe`.
//! O instalador usa mais dois: `--setup-wiresock` (que eleva `--install-wiresock`) e `--quit`.

mod app;
mod commands;
mod discord;
mod proton;
mod routes;
mod tunnel;
mod util;
mod wireguard;
mod wiresock;

use app::App;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Manager, WindowEvent,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--tunnel-worker") => std::process::exit(tunnel::worker_main(&args[1..]) as i32),
        Some("--network-restore") => std::process::exit(tunnel::network_restore_main() as i32),
        Some("--setup-wiresock") => std::process::exit(wiresock::setup_main(&args[1..]) as i32),
        Some("--install-wiresock") => std::process::exit(wiresock::install_main(&args[1..]) as i32),
        Some("--quit") => std::process::exit(tunnel::quit_main() as i32),
        Some("--route-probe") => {
            println!("{}", serde_json::to_string(&tunnel::public_exit(true)).unwrap_or_default());
        }
        _ => run_gui(args.iter().any(|a| a == "--hidden")),
    }
}

fn run_gui(hidden: bool) {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| commands::show_main(app)))
        .manage(App::new())
        .manage(commands::WindowSize::default())
        .invoke_handler(commands::handler())
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                api.prevent_close();
                let _ = window.hide();
            }
            WindowEvent::Resized(size) if window.label() == "main" => commands::note_resize(window, *size),
            WindowEvent::Destroyed if window.label() == "logs" => commands::logs_closed(window.app_handle()),
            _ => {}
        })
        .setup(move |app| {
            // Só depois da instância única: uma segunda abertura apagaria o perfil em uso da primeira.
            tunnel::clear_profiles(&util::data_dir().join("run"));
            util::log("app", format!("PhoenixLiveBypass {} iniciado", app.package_info().version));
            build_tray(app.handle())?;
            commands::setup_window(app.handle());
            if hidden {
                App::restore_on_boot(app.handle().clone());
            } else {
                commands::show_main(app.handle());
            }
            let handle = app.handle().clone();
            tunnel::on_quit_request(move || quit_app(&handle));
            commands::refresh_startup();
            let handle = app.handle().clone();
            std::thread::spawn(move || App::watch(handle));
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("falha ao iniciar a interface");
}

fn quit_app(app: &tauri::AppHandle) {
    app.state::<App>().shutdown();
    app.exit(0);
}

fn build_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Abrir", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Ativar ou desativar bypass", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    TrayIconBuilder::with_id("tray")
        .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?)
        .tooltip("PhoenixLiveBypass")
        .menu(&Menu::with_items(app, &[&open, &toggle, &quit])?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => commands::show_main(app),
            "toggle" => commands::toggle_from_tray(app.clone()),
            "quit" => {
                let app = app.clone();
                std::thread::spawn(move || quit_app(&app));
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                commands::show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}
