//! Descoberta, encerramento e abertura do Discord.
//!
//! O Phoenix oficial (o cliente novo, em Rust) NÃO se chama `discord-phoenix.exe`. Ele divide a
//! raiz com o Electron e fica em uma pasta própria por versão:
//!
//! ```text
//! %LOCALAPPDATA%\Discord\
//!   Discord.exe              iniciador (escolhe qual cliente abrir)
//!   launcher_settings.toml   distribution = "phoenix"
//!   app-1.0.9275\            cliente antigo (Electron), continua no disco
//!   phoenix-2.0.101989\
//!     Discord.exe            o cliente
//!     discord_media.exe      motor de mídia, um executável SEPARADO
//! ```
//!
//! O escopo do túnel é a pasta raiz inteira: vale para qualquer versão (inclusive a que o iniciador baixar
//! durante o reinício), para o motor de mídia e para o atualizador.

use crate::util::{local_app_data, log, wide};
use std::{
    collections::HashSet,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::{
            Diagnostics::ToolHelp::*,
            Threading::{
                OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            },
        },
    },
};

#[derive(Clone, Debug, PartialEq)]
pub struct Install {
    pub id: String,
    pub label: String,
    /// Entrada de AllowedApps: pasta terminada em `\`, ou o caminho exato de um exe avulso.
    pub scope: String,
    pub launch: PathBuf,
    pub phoenix: bool,
}

/// Maior versão entre subpastas `<prefixo>1.2.3` que tenham mesmo um Discord.exe.
fn newest_version_dir(root: &Path, prefix: &str) -> Option<PathBuf> {
    let mut found: Vec<(Vec<u64>, PathBuf)> = fs::read_dir(root)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            let version = name.strip_prefix(prefix)?;
            let parts = version.split('.').map(|p| p.parse().ok()).collect::<Option<Vec<u64>>>()?;
            has_discord_exe(&e.path()).then(|| (parts, e.path()))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, p)| p)
}

fn has_discord_exe(dir: &Path) -> bool {
    ["Discord.exe", "DiscordPTB.exe", "DiscordCanary.exe", "DiscordDevelopment.exe"]
        .iter()
        .any(|n| dir.join(n).is_file())
}

fn folder_scope(dir: &Path) -> String {
    format!("{}\\", dir.display().to_string().trim_end_matches('\\'))
}

/// Uma raiz do instalador oficial (estável, PTB, Canary). `None` se não houver cliente nela.
fn official_root(root: &Path, name: &str) -> Option<Install> {
    let launcher = root.join(format!("{name}.exe"));
    let phoenix_dir = newest_version_dir(root, "phoenix-");
    let classic_dir = newest_version_dir(root, "app-");
    // Sem o arquivo do iniciador, a presença da pasta phoenix-* decide.
    let wants_phoenix = match fs::read_to_string(root.join("launcher_settings.toml")) {
        Ok(text) => launcher_selects_phoenix(&text),
        Err(_) => classic_dir.is_none(),
    };
    let phoenix = phoenix_dir.is_some() && (wants_phoenix || classic_dir.is_none());
    let version_dir = if phoenix { phoenix_dir? } else { classic_dir? };
    let launch = if launcher.is_file() { launcher } else { version_dir.join(format!("{name}.exe")) };
    let channel = name.trim_start_matches("Discord");
    let suffix = if channel.is_empty() { String::new() } else { format!(" {channel}") };
    Some(Install {
        id: name.to_string(),
        label: if phoenix { format!("Discord Phoenix{suffix}") } else { format!("Discord{suffix} (clássico)") },
        scope: folder_scope(root),
        launch,
        phoenix,
    })
}

fn launcher_selects_phoenix(toml: &str) -> bool {
    toml.lines().any(|line| {
        let Some((key, value)) = line.split_once('=') else { return false };
        key.trim() == "distribution" && value.trim().trim_matches(['"', '\'']).eq_ignore_ascii_case("phoenix")
    })
}

/// Todas as instalações conhecidas, Phoenix primeiro.
pub fn find_installs() -> Vec<Install> {
    find_installs_in(&local_app_data(), &running_paths())
}

fn find_installs_in(base: &Path, running: &[PathBuf]) -> Vec<Install> {
    let mut found: Vec<Install> = ["Discord", "DiscordPTB", "DiscordCanary", "DiscordDevelopment"]
        .iter()
        .filter_map(|name| official_root(&base.join(name), name))
        .collect();

    // Phoenix oficial instalado à parte, como o Sunbird faz.
    let separate = base.join("DiscordPhoenix");
    let exe = separate.join("app").join("Discord.exe");
    if exe.is_file() {
        let sunbird = base.join("Sunbird").join("sunbird.exe");
        let modded = sunbird.is_file();
        found.push(Install {
            id: "DiscordPhoenix".into(),
            label: if modded { "Discord Phoenix (Sunbird)" } else { "Discord Phoenix (separado)" }.into(),
            scope: folder_scope(&separate),
            launch: if modded { sunbird } else { exe },
            phoenix: true,
        });
    }

    // Cliente não oficial `discord-phoenix*.exe`: portátil, então só dá para achar rodando. O
    // escopo é o exe exato, porque ele pode estar em Downloads ao lado de qualquer coisa.
    for path in running {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        if name.starts_with("discord-phoenix") && name.ends_with(".exe") {
            let scope = path.display().to_string();
            if !found.iter().any(|i| i.scope.eq_ignore_ascii_case(&scope)) {
                found.push(Install {
                    id: "ProjectPhoenix".into(),
                    label: "Project Phoenix (não oficial)".into(),
                    scope,
                    launch: path.clone(),
                    phoenix: true,
                });
            }
        }
    }
    found.sort_by_key(|i| !i.phoenix);
    found
}

/// O escolhido nas configurações; no automático, o que está aberto e, sem nenhum, o Phoenix.
pub fn choose(installs: &[Install], preferred: &str, running: &[PathBuf]) -> Option<Install> {
    if preferred != "auto" {
        if let Some(i) = installs.iter().find(|i| i.id == preferred) {
            return Some(i.clone());
        }
    }
    installs
        .iter()
        .find(|i| running.iter().any(|p| in_scope(p, &i.scope)))
        .or_else(|| installs.first())
        .cloned()
}

pub fn in_scope(path: &Path, scope: &str) -> bool {
    let path = path.display().to_string().to_lowercase();
    let scope = scope.to_lowercase();
    if scope.ends_with('\\') { path.starts_with(&scope) } else { path == scope }
}

// ------------------------------------------------------------ processos

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { let _ = CloseHandle(self.0); }
    }
}

/// (pid, nome do executável) de todos os processos.
pub fn processes() -> Vec<(u32, String)> {
    let mut out = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let snap = Handle(snap);
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap.0, &mut entry).is_ok();
        while ok {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            out.push((entry.th32ProcessID, String::from_utf16_lossy(&entry.szExeFile[..len])));
            ok = Process32NextW(snap.0, &mut entry).is_ok();
        }
    }
    out
}

pub fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize])))
    }
}

fn running_paths() -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    processes()
        .into_iter()
        .filter(|(_, name)| name.to_lowercase().contains("discord"))
        .filter_map(|(pid, _)| process_path(pid))
        .filter(|p| seen.insert(p.clone()))
        .collect()
}

pub fn current(preferred: &str) -> Option<Install> {
    let running = running_paths();
    choose(&find_installs_in(&local_app_data(), &running), preferred, &running)
}

fn pids_in_scope(scope: &str) -> Vec<u32> {
    let own = std::process::id();
    processes()
        .into_iter()
        .filter(|(pid, _)| *pid != own && process_path(*pid).is_some_and(|p| in_scope(&p, scope)))
        .map(|(pid, _)| pid)
        .collect()
}

pub fn is_running(install: &Install) -> bool {
    !pids_in_scope(&install.scope).is_empty()
}

/// Encerra só os processos cujo executável está dentro da instalação escolhida.
pub fn close(install: &Install) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let pids = pids_in_scope(&install.scope);
        if pids.is_empty() {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!("{} não fechou. Feche-o pela bandeja e tente de novo.", install.label));
        }
        for pid in pids {
            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                    let h = Handle(h);
                    let _ = TerminateProcess(h.0, 0);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Abre pelo iniciador oficial. Com `wait`, espera o cliente aparecer dentro do escopo do túnel.
pub fn launch(install: &Install, wait: bool) -> Result<(), String> {
    const DETACHED_PROCESS: u32 = 0x8;
    Command::new(&install.launch)
        .current_dir(install.launch.parent().unwrap_or(Path::new(".")))
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .map_err(|e| format!("Não foi possível abrir o {}: {e}", install.label))?;
    if !wait {
        return Ok(());
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        // O iniciador fica na raiz; o cliente, em uma subpasta. Só o segundo conta como aberto.
        let opened = pids_in_scope(&install.scope).into_iter().filter_map(process_path).any(|p| {
            !install.scope.ends_with('\\') || p.parent().map(folder_scope).as_deref() != Some(&install.scope)
        });
        if opened {
            log("discord", format!("{} aberto", install.label));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(format!("O {} não abriu em 30 segundos. Abra-o manualmente.", install.label))
}

/// Abre um endereço https no navegador padrão.
pub fn open_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Endereço recusado.".into());
    }
    shell_open(url)
}

pub fn shell_open(target: &str) -> Result<(), String> {
    use windows::{core::PCWSTR, Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL}};
    let (verb, file) = (wide("open"), wide(target));
    let r = unsafe {
        ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(file.as_ptr()), None, None, SW_SHOWNORMAL)
    };
    if r.0 as usize > 32 { Ok(()) } else { Err("O Windows não conseguiu abrir o endereço.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"x").unwrap();
    }

    fn sandbox(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("plb-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// O layout real observado em 2026-12-19: Electron e Phoenix lado a lado.
    fn real_layout(base: &Path, distribution: &str) {
        let root = base.join("Discord");
        touch(&root.join("Discord.exe"));
        touch(&root.join("app-1.0.9275").join("Discord.exe"));
        touch(&root.join("phoenix-2.0.101652").join("Discord.exe"));
        touch(&root.join("phoenix-2.0.101989").join("Discord.exe"));
        touch(&root.join("phoenix-2.0.101989").join("discord_media.exe"));
        fs::write(root.join("launcher_settings.toml"), format!("distribution = \"{distribution}\"\n")).unwrap();
    }

    #[test]
    fn official_phoenix_is_found_next_to_the_classic_client() {
        let base = sandbox("phoenix");
        real_layout(&base, "phoenix");
        let found = find_installs_in(&base, &[]);
        assert_eq!(found.len(), 1);
        assert!(found[0].phoenix);
        assert_eq!(found[0].label, "Discord Phoenix");
        assert_eq!(found[0].launch, base.join("Discord").join("Discord.exe"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn scope_covers_media_engine_and_future_versions_but_not_siblings() {
        let base = sandbox("scope");
        real_layout(&base, "phoenix");
        let scope = find_installs_in(&base, &[])[0].scope.clone();
        let root = base.join("Discord");
        assert!(in_scope(&root.join("phoenix-2.0.101989").join("discord_media.exe"), &scope));
        assert!(in_scope(&root.join("phoenix-9.9.9").join("Discord.exe"), &scope));
        assert!(!in_scope(&base.join("DiscordPTB").join("Discord.exe"), &scope));
        assert!(!in_scope(&base.join("Chrome").join("chrome.exe"), &scope));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn switching_back_to_classic_is_respected() {
        let base = sandbox("classic");
        real_layout(&base, "stable");
        assert!(!find_installs_in(&base, &[])[0].phoenix);
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn versions_compare_as_numbers() {
        let base = sandbox("versions");
        touch(&base.join("phoenix-2.0.99").join("Discord.exe"));
        touch(&base.join("phoenix-2.0.101").join("Discord.exe"));
        fs::create_dir_all(base.join("phoenix-3.0.0")).unwrap(); // sem exe: atualização pela metade
        assert_eq!(newest_version_dir(&base, "phoenix-").unwrap(), base.join("phoenix-2.0.101"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn unofficial_portable_client_is_scoped_to_its_exact_exe() {
        let base = sandbox("portable");
        let exe = PathBuf::from(r"C:\Users\a\Downloads\discord-phoenix-0.1.0-beta.3.3-windows-x86_64.exe");
        let found = find_installs_in(&base, std::slice::from_ref(&exe));
        assert_eq!(found[0].scope, exe.display().to_string());
        assert!(!in_scope(Path::new(r"C:\Users\a\Downloads\outro.exe"), &found[0].scope));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn auto_prefers_the_running_client_then_phoenix() {
        let mk = |id: &str, phoenix| Install {
            id: id.into(), label: id.into(), scope: format!(r"C:\{id}\"), launch: PathBuf::new(), phoenix,
        };
        let all = [mk("A", true), mk("B", false)];
        let running = [PathBuf::from(r"C:\b\app-1\Discord.exe")];
        assert_eq!(choose(&all, "auto", &running).unwrap().id, "B");
        assert_eq!(choose(&all, "auto", &[]).unwrap().id, "A");
        assert_eq!(choose(&all, "B", &[]).unwrap().id, "B");
        assert_eq!(choose(&all, "sumiu", &[]).unwrap().id, "A");
    }

    /// Mostra o que existe neste computador. `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore = "depende do computador"]
    fn this_computer() {
        for i in find_installs() {
            println!("{i:?}");
        }
        let chosen = current("auto").expect("nenhum Discord encontrado");
        for (pid, name) in processes() {
            if let Some(p) = process_path(pid).filter(|p| p.display().to_string().to_lowercase().contains("discord")) {
                println!("{} {name} {}", if in_scope(&p, &chosen.scope) { "TUNEL " } else { "direto" }, p.display());
            }
        }
    }
}
