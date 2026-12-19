//! Pasta de dados, configurações persistidas e log.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const APP_NAME: &str = "PhoenixLiveBypass";

pub fn local_app_data() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir)
}

/// `%LOCALAPPDATA%\PhoenixLiveBypass`. Pasta própria: nada do GoLiveBypass original é tocado.
pub fn data_dir() -> PathBuf {
    // Os testes nunca mexem nas configurações de verdade.
    #[cfg(test)]
    let dir = std::env::temp_dir().join(format!("plb-data-{}", std::process::id()));
    #[cfg(not(test))]
    let dir = local_app_data().join(APP_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn log_dir() -> PathBuf {
    let dir = data_dir().join("logs");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn log_path() -> PathBuf {
    log_dir().join("phoenixlivebypass.log")
}

/// UTF-16 terminado em zero, para as APIs do Windows.
pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

/// Grava em arquivo temporário e troca no final: uma queda no meio não deixa arquivo pela metade.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    let mut f = fs::File::create(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)
}

// ------------------------------------------------------------------ log

static LOG: Mutex<()> = Mutex::new(());
const MAX_LOG: u64 = 1024 * 1024;

/// Uma linha no log. Quem chama não deve passar senha, token ou chave; `redact` é a segunda barreira.
pub fn log(area: &str, msg: impl AsRef<str>) {
    let _guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let path = log_path();
    if fs::metadata(&path).map(|m| m.len() > MAX_LOG).unwrap_or(false) {
        let _ = fs::rename(&path, path.with_extension("old.log"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "{now} [{area}] {}", redact(msg.as_ref()));
    }
}

/// Remove e-mails, chaves base64 longas e o nome do usuário do Windows.
pub fn redact(text: &str) -> String {
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let text = if home.len() > 3 { text.replace(&home, "%USERPROFILE%") } else { text.to_string() };
    text.split_inclusive(char::is_whitespace)
        .map(|token| {
            let word = token.trim_end();
            let tail = &token[word.len()..];
            let is_key = word.len() >= 40
                && word.chars().all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(c));
            if word.contains('@') && word.contains('.') && !word.starts_with("http") {
                format!("<email>{tail}")
            } else if is_key {
                format!("<chave>{tail}")
            } else {
                token.to_string()
            }
        })
        .collect()
}

/// Últimos `max` bytes de um arquivo, como texto.
pub fn tail(path: &Path, max: u64) -> String {
    let Ok(mut f) = fs::File::open(path) else { return String::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let _ = f.seek(SeekFrom::Start(len.saturating_sub(max)));
    let mut buf = Vec::new();
    let _ = f.read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

// -------------------------------------------------------- configurações

/// Rota escolhida, com o que é preciso para montar o perfil sem consultar a Proton de novo.
#[derive(Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedRoute {
    pub server: String,
    pub country: String,
    pub city: String,
    pub tier: String,
    pub load: i64,
    pub score: f64,
    pub ping_ms: u32,
    /// Escolhida à mão: nunca é trocada na ativação.
    pub manual: bool,
    pub entry_ip: String,
    pub public_key: String,
}

impl SavedRoute {
    pub fn from_route(r: &crate::routes::Route, manual: bool) -> Self {
        Self {
            server: r.server.clone(),
            country: r.country.clone(),
            city: r.city.clone(),
            tier: r.tier.clone(),
            load: r.load,
            score: r.score,
            ping_ms: r.ping_ms,
            manual,
            entry_ip: r.entry_ip.clone(),
            public_key: r.public_key.clone(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// "proton" ou "custom"
    pub vpn_mode: String,
    pub wg_conf_name: String,
    pub auto_failover: bool,
    pub avoid_free_mexico: bool,
    /// "auto", "manual" ou vazio (ainda não escolhido)
    pub route_preference: String,
    pub route_prompted: bool,
    pub last_server: Option<SavedRoute>,
    pub discord_client: String,
    pub compact_window: bool,
    /// A pessoa quer o bypass ligado: ele volta quando o Windows abre o app.
    pub bypass_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            vpn_mode: "proton".into(),
            wg_conf_name: String::new(),
            auto_failover: true,
            avoid_free_mexico: false,
            route_preference: String::new(),
            route_prompted: false,
            last_server: None,
            discord_client: "auto".into(),
            compact_window: false,
            bypass_enabled: false,
        }
    }
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

impl Settings {
    pub fn load() -> Self {
        fs::read(settings_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_atomic(&settings_path(), &json)
            .map_err(|e| format!("Não foi possível salvar as configurações: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redact_hides_secrets_and_keeps_text() {
        let out = redact("conta fulano@proton.me chave dQL3GTtbIcz8OhVTFpYTQd+//OcqOYg6LAFOfel2VBw= rota US-FREE#132");
        assert_eq!(out, "conta <email> chave <chave> rota US-FREE#132");
    }

    #[test]
    fn unknown_or_missing_settings_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"vpnMode":"custom","novoCampo":1}"#).unwrap();
        assert_eq!(s.vpn_mode, "custom");
        assert!(s.auto_failover);
        assert!(!s.bypass_enabled);
    }
}
