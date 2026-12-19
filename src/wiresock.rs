//! Instala o WireSock sozinho, para a pessoa não precisar baixar nada à parte.
//!
//! O instalador oficial é baixado sem elevação. O processo elevado só o executa se o conteúdo for
//! exatamente o da versão conhecida, com o arquivo travado entre a conferência e a execução.

use crate::{
    tunnel::{self, locked_path, run_elevated},
    util::{data_dir, log},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    os::windows::{
        fs::OpenOptionsExt,
        io::AsRawHandle,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::HANDLE, Storage::FileSystem::FILE_SHARE_READ, System::Threading::GetExitCodeProcess,
};

/// Release oficial 3.8.2.1 (x64), o mesmo que o GoLiveBypass usa.
const URL: &str = "https://wiresock.net/_api/download-release.php?product=wiresock-secure-connect-sdk&platform=x64&version=3.8.2.1&channel=winget";
const SHA256: &str = "3fa1ca6e595ff64ee638ccda8c14c8c5c6b65099130c4345f94464bcc3a0469c";
const MAX_BYTES: u64 = 32 * 1024 * 1024;

const EXIT_BAD_FILE: u32 = 201;
const EXIT_TIMEOUT: u32 = 202;
const EXIT_SPAWN: u32 = 203;

fn digest(mut file: &fs::File) -> Option<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash).ok()?;
    Some(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn download(to: &Path) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(180)))
        .build()
        .into();
    let mut response = agent.get(URL).call().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    response.body_mut().as_reader().take(MAX_BYTES).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    fs::write(to, bytes).map_err(|e| e.to_string())?;
    let file = fs::File::open(to).map_err(|e| e.to_string())?;
    if digest(&file).as_deref() != Some(SHA256) {
        return Err("o arquivo baixado não é o instalador oficial esperado".into());
    }
    Ok(())
}

fn explain(code: u32) -> String {
    match code {
        1602 | 1223 => "A instalação do WireSock foi cancelada.".into(),
        3010 | 1641 => "O WireSock foi instalado, mas o Windows precisa reiniciar. Reinicie e abra o app de novo.".into(),
        EXIT_BAD_FILE => "O instalador do WireSock foi alterado no caminho e não foi executado.".into(),
        EXIT_TIMEOUT => "A instalação do WireSock demorou demais. Reinicie o Windows e tente de novo.".into(),
        _ => format!("O WireSock não foi instalado (código {code}). Baixe-o em wiresock.net e tente de novo."),
    }
}

/// Instala o WireSock se ele não existir. Uma versão já instalada nunca é trocada: ela pode
/// pertencer a outro programa.
pub fn ensure(window: Option<isize>, starting: impl FnOnce()) -> Result<(), String> {
    if tunnel::find_client().is_some() {
        return Ok(());
    }
    starting();
    log("wiresock", "não encontrado; baixando o instalador oficial");
    let setup = data_dir().join(format!("wiresock-setup-{}.exe", std::process::id()));
    let result = download(&setup)
        .or_else(|e| {
            log("wiresock", format!("download falhou, tentando de novo: {e}"));
            download(&setup)
        })
        .map_err(|e| format!("Não foi possível baixar o WireSock: {e}. Confira a internet e tente de novo."))
        .and_then(|_| install(&setup, window));
    let _ = fs::remove_file(&setup);
    log("wiresock", match &result {
        Ok(()) => "instalado".to_string(),
        Err(e) => e.clone(),
    });
    result
}

fn install(setup: &Path, window: Option<isize>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let process = run_elevated(&exe, &format!("--install-wiresock \"{}\"", setup.display()), window)?;
    let raw = HANDLE(process.as_raw_handle());
    if !tunnel::wait(raw, 330_000) {
        return Err(explain(EXIT_TIMEOUT));
    }
    let mut code = 1;
    unsafe { let _ = GetExitCodeProcess(raw, &mut code); }
    if code == 0 && tunnel::find_client().is_some() { Ok(()) } else { Err(explain(code)) }
}

/// Abre o instalador impedindo alterações e só o aceita se for o oficial.
fn lock_setup(path: &Path, expected: &str) -> Option<(fs::File, PathBuf)> {
    let file = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path).ok()?;
    (digest(&file)? == expected).then_some(())?;
    let real = locked_path(&file)?;
    Some((file, real))
}

/// Lado elevado.
pub fn install_main(args: &[String]) -> u32 {
    let Some((_lock, setup)) = args.first().and_then(|p| lock_setup(Path::new(p), SHA256)) else {
        return EXIT_BAD_FILE;
    };
    let Ok(mut child) = Command::new(setup).args(["/quiet", "/norestart"]).creation_flags(0x0800_0000).spawn() else {
        return EXIT_SPAWN;
    };
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.code().unwrap_or(1) as u32,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(250)),
            // Interromper no meio deixaria o driver pela metade: só deixa de esperar.
            _ => return EXIT_TIMEOUT,
        }
    }
}

/// Chamado pelo instalador do app. O argumento é a janela dele, dona do pedido de permissão.
pub fn setup_main(args: &[String]) -> u32 {
    let window = args.first().and_then(|w| w.parse().ok());
    ensure(window, || ()).is_err() as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_expected_file_is_accepted_and_it_stays_locked() {
        let path = data_dir().join("setup-teste.exe");
        fs::write(&path, "abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(lock_setup(&path, SHA256).is_none());
        assert_eq!(install_main(&[path.display().to_string()]), EXIT_BAD_FILE);
        assert_eq!(install_main(&[]), EXIT_BAD_FILE);
        let locked = lock_setup(&path, abc).unwrap();
        assert!(locked.1.is_file());
        assert!(fs::write(&path, "outro").is_err(), "trocar o arquivo depois da conferência");
        assert!(fs::remove_file(&path).is_err());
        drop(locked);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    #[ignore = "usa a rede"]
    fn official_download_matches_the_known_hash() {
        let path = data_dir().join("setup-oficial.exe");
        download(&path).unwrap();
        fs::remove_file(&path).unwrap();
    }
}
