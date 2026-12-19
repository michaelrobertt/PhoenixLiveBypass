//! Túnel por aplicativo com o cliente WireSock.
//!
//! O WireSock precisa de administrador; a interface e o Discord NÃO. Por isso o próprio exe é
//! reaberto elevado no modo `--tunnel-worker`, que só sabe fazer uma coisa: manter o
//! `wiresock-client.exe` vivo com um perfil já saneado. Conversa com a interface:
//!
//! ```text
//! interface ── evento stop/reload ──▶ worker elevado ──▶ wiresock-client.exe (num Job)
//!     ▲                                                          │
//!     └──────────────── pipe com a saída do WireSock ◀───────────┘
//! ```
//!
//! Se a interface, o worker ou o WireSock morrer, o Job e as esperas derrubam o resto: não sobra
//! túnel órfão nem serviço instalado.

use crate::{
    discord,
    util::{data_dir, log, wide},
    wireguard,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{ERROR_CANCELLED, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, GetFinalPathNameByHandleW, VerQueryValueW,
            FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_NAME_NORMALIZED, FILE_SHARE_READ, PIPE_ACCESS_INBOUND,
            VS_FIXEDFILEINFO,
        },
        System::{
            JobObjects::*,
            Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT},
            Threading::*,
        },
        UI::{
            Shell::{
                FOLDERID_ProgramFiles, SHGetKnownFolderPath, ShellExecuteExW, KF_FLAG_DEFAULT,
                SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
            },
            WindowsAndMessaging::SW_HIDE,
        },
    },
};

const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;
const CLIENT_EXE: &str = "wiresock-client.exe";

// Códigos de saída do worker. Ficam longe dos códigos do Windows para não confundir.
const EXIT_BAD_ARGS: u32 = 101;
const EXIT_BAD_CLIENT: u32 = 102;
const EXIT_BAD_PROFILE: u32 = 103;
const EXIT_CLIENT_DIED: u32 = 104;
const EXIT_SPAWN: u32 = 105;
const EXIT_ALREADY_RUNNING: u32 = 106;

fn explain(code: u32) -> String {
    match code {
        EXIT_BAD_CLIENT => "O WireSock encontrado não está na pasta Arquivos de Programas.".into(),
        EXIT_BAD_PROFILE => "O perfil do túnel foi alterado ou está inválido.".into(),
        EXIT_CLIENT_DIED => "O WireSock fechou logo depois de iniciar. Veja o log para o motivo.".into(),
        EXIT_SPAWN => "O Windows não deixou o WireSock iniciar.".into(),
        EXIT_ALREADY_RUNNING => "Outro programa já está usando o WireSock. Feche-o e tente de novo.".into(),
        _ => format!("O túnel parou (código {code})."),
    }
}

// ------------------------------------------------------------ WireSock

fn program_files() -> Option<PathBuf> {
    // Pergunta ao Windows em vez de ler a variável de ambiente, que qualquer programa pode trocar.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Antes desta versão o WireSock erra a soma de verificação de pacotes fragmentados.
const GOOD_VERSION: [u16; 4] = [3, 8, 2, 1];

fn file_version(path: &Path) -> [u16; 4] {
    let name = wide(path);
    unsafe {
        let size = GetFileVersionInfoSizeW(PCWSTR(name.as_ptr()), None);
        let mut data = vec![0u8; size as usize];
        let (mut info, mut len) = (std::ptr::null_mut(), 0);
        let root = wide("\\");
        if size == 0
            || GetFileVersionInfoW(PCWSTR(name.as_ptr()), None, size, data.as_mut_ptr() as _).is_err()
            || !VerQueryValueW(data.as_ptr() as _, PCWSTR(root.as_ptr()), &mut info, &mut len).as_bool()
        {
            return [0; 4];
        }
        let v = std::ptr::read_unaligned(info as *const VS_FIXEDFILEINFO);
        [v.dwFileVersionMS >> 16, v.dwFileVersionMS, v.dwFileVersionLS >> 16, v.dwFileVersionLS].map(|n| n as u16)
    }
}

/// O `wiresock-client.exe` mais novo em `Arquivos de Programas\WireSock*\{sdk,bin,.}`.
pub fn find_client() -> Option<PathBuf> {
    fs::read_dir(program_files()?)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("wiresock"))
        .flat_map(|e| ["sdk", "bin", ""].map(|sub| e.path().join(sub).join(CLIENT_EXE)))
        .filter(|p| p.is_file())
        .max_by_key(|p| file_version(p))
}

pub fn client_running() -> bool {
    discord::processes().iter().any(|(_, name)| name.eq_ignore_ascii_case(CLIENT_EXE))
}

// ------------------------------------------------------------- eventos

struct Event(OwnedHandle);

impl Event {
    /// Cria (ou abre, se já existir) um evento de reinício automático visível na sessão do usuário.
    fn named(id: &str, kind: &str) -> Result<Self, String> {
        let name = wide(format!("Local\\PLB-{id}-{kind}"));
        unsafe {
            CreateEventW(None, false, false, PCWSTR(name.as_ptr()))
                .map(|h| Self(OwnedHandle::from_raw_handle(h.0)))
                .map_err(|e| format!("Falha interna ao preparar o túnel: {e}"))
        }
    }
    fn set(&self) {
        unsafe { let _ = SetEvent(self.raw()); }
    }
    fn raw(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

pub fn wait(handle: HANDLE, ms: u32) -> bool {
    unsafe { WaitForSingleObject(handle, ms) == WAIT_OBJECT_0 }
}

fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn slot_path(dir: &Path, slot: usize) -> PathBuf {
    dir.join(format!("tunnel-{}.conf", slot % 2))
}

// ------------------------------------------------------ lado interface

pub struct Tunnel {
    worker: OwnedHandle,
    stop: Event,
    reload: Event,
    dir: PathBuf,
    slot: AtomicUsize,
}

impl Tunnel {
    /// Pede elevação (UAC) e inicia o túnel com `profile`, já saneado.
    pub fn start(profile: &str, window: Option<isize>) -> Result<Self, String> {
        let client = find_client()
            .ok_or("O WireSock não está instalado. Baixe o WireSock Secure Connect em wiresock.net e tente de novo.")?;
        if client_running() {
            return Err(explain(EXIT_ALREADY_RUNNING));
        }
        let version = file_version(&client);
        if version < GOOD_VERSION {
            log("tunel", format!("aviso: WireSock {version:?} é antigo; atualize para 3.8.2.1 ou mais novo"));
        }
        let id: String = rand::random::<[u8; 16]>().iter().map(|b| format!("{b:02x}")).collect();
        let dir = data_dir().join("run");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        fs::write(slot_path(&dir, 0), profile).map_err(|e| format!("Não foi possível gravar o perfil: {e}"))?;
        let (stop, reload) = (Event::named(&id, "stop")?, Event::named(&id, "reload")?);
        let pipe = create_pipe(&id)?;

        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let args = format!(
            "--tunnel-worker {} {id} \"{}\" \"{}\"",
            std::process::id(),
            client.display(),
            dir.display()
        );
        let worker = match run_elevated(&exe, &args, window) {
            Ok(h) => h,
            Err(e) => {
                clear_profiles(&dir);
                return Err(e);
            }
        };
        std::thread::spawn(move || relay_log(pipe));
        log("tunel", "worker iniciado");
        Ok(Self { worker, stop, reload, dir, slot: AtomicUsize::new(0) })
    }

    /// Troca o perfil sem novo pedido de UAC. O slot em uso está travado pelo worker; grava no outro.
    pub fn switch(&self, profile: &str) -> Result<(), String> {
        let next = self.slot.load(Ordering::SeqCst) + 1;
        fs::write(slot_path(&self.dir, next), profile).map_err(|e| format!("Não foi possível gravar o perfil: {e}"))?;
        self.slot.store(next, Ordering::SeqCst);
        self.reload.set();
        Ok(())
    }

    /// `Ok` enquanto o túnel está de pé; senão, o motivo da parada.
    pub fn check(&self) -> Result<(), String> {
        let h = HANDLE(self.worker.as_raw_handle());
        if !wait(h, 0) {
            return Ok(());
        }
        let mut code = 0;
        unsafe { let _ = GetExitCodeProcess(h, &mut code); }
        Err(explain(code))
    }

    /// Devolve se a parada foi confirmada. Com o worker já morto, só limpa o perfil.
    pub fn stop(&self) -> bool {
        self.stop.set();
        let stopped = wait(HANDLE(self.worker.as_raw_handle()), 10_000);
        clear_profiles(&self.dir);
        log("tunel", if stopped { "parado" } else { "o worker não confirmou a parada em 10 s" });
        stopped
    }

    /// Um túnel cujo worker já terminou.
    #[cfg(test)]
    pub fn dead() -> Self {
        let mut child = Command::new(system32("whoami.exe")).stdout(Stdio::null()).spawn().unwrap();
        child.wait().unwrap();
        Self {
            worker: child.into(),
            stop: Event::named("teste", "stop").unwrap(),
            reload: Event::named("teste", "reload").unwrap(),
            dir: std::env::temp_dir().join("plb-inexistente"),
            slot: AtomicUsize::new(0),
        }
    }
}

/// Os perfis contêm a chave privada: só existem em disco enquanto o túnel está ligado.
pub fn clear_profiles(dir: &Path) {
    for slot in 0..2 {
        let _ = fs::remove_file(slot_path(dir, slot));
    }
}

fn create_pipe(id: &str) -> Result<fs::File, String> {
    let name = wide(format!(r"\\.\pipe\PLB-{id}"));
    unsafe {
        let h = CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            64 * 1024,
            0,
            None,
        );
        if h.is_invalid() {
            return Err("Falha interna ao preparar o log do túnel.".into());
        }
        Ok(fs::File::from_raw_handle(h.0))
    }
}

fn relay_log(pipe: fs::File) {
    unsafe { let _ = ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None); }
    let mut reader = BufReader::new(pipe);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line).is_ok_and(|n| n > 0) {
        let text = String::from_utf8_lossy(&line);
        if !text.trim().is_empty() {
            log("wiresock", text.trim());
        }
        line.clear();
    }
}

/// `window`: sem uma janela dona, o pedido de permissão pode só piscar na barra de tarefas.
pub fn run_elevated(exe: &Path, args: &str, window: Option<isize>) -> Result<OwnedHandle, String> {
    let (verb, file, params) = (wide("runas"), wide(exe), wide(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: HWND(window.unwrap_or(0) as _),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                "Permissão de administrador negada. Sem ela o túnel não pode ser criado.".to_string()
            } else {
                format!("Não foi possível pedir permissão de administrador: {e}")
            }
        })?;
        Ok(OwnedHandle::from_raw_handle(info.hProcess.0))
    }
}

/// "Restaurar internet": limpa bloqueios que um WireSock interrompido possa ter deixado.
pub fn network_restore(window: Option<isize>) -> Result<(), String> {
    if client_running() {
        return Err(explain(EXIT_ALREADY_RUNNING));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let h = run_elevated(&exe, "--network-restore", window)?;
    let raw = HANDLE(h.as_raw_handle());
    if !wait(raw, 30_000) {
        return Err("a restauração demorou demais".into());
    }
    let mut code = 1;
    unsafe { let _ = GetExitCodeProcess(raw, &mut code); }
    if code == 0 { Ok(()) } else { Err(format!("o WireSock devolveu o código {code}")) }
}

pub fn network_restore_main() -> u32 {
    if client_running() {
        return EXIT_ALREADY_RUNNING;
    }
    let reset = match find_client() {
        Some(c) => Command::new(c)
            .arg("reset-network-lock")
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .status()
            .is_ok_and(|s| s.success()),
        None => true,
    };
    let _ = Command::new(system32("ipconfig.exe")).arg("/flushdns").creation_flags(CREATE_NO_WINDOW_FLAG).status();
    if reset { 0 } else { 1 }
}

fn system32(name: &str) -> PathBuf {
    let mut buf = [0u16; 260];
    let n = unsafe { windows::Win32::System::SystemInformation::GetSystemDirectoryW(Some(&mut buf)) } as usize;
    PathBuf::from(String::from_utf16_lossy(&buf[..n])).join(name)
}

// ---------------------------------------------------- fechar o app

/// Avisado pelo instalador para o app sair direito: desliga o túnel e reabre o Discord.
fn quit_event() -> Result<Event, String> {
    Event::named("app", "quit")
}

pub fn on_quit_request(quit: impl FnOnce() + Send + 'static) {
    let Ok(event) = quit_event() else { return };
    std::thread::spawn(move || {
        if wait(event.raw(), u32::MAX) {
            quit();
        }
    });
}

/// `--quit`: pede para o app aberto sair e espera. Devolve 1 se algum processo dele ficou.
pub fn quit_main() -> u32 {
    let name = format!("{}.exe", crate::util::APP_NAME);
    let others = || {
        discord::processes().iter().any(|(pid, n)| *pid != std::process::id() && n.eq_ignore_ascii_case(&name))
    };
    if !others() {
        return 0;
    }
    let Ok(event) = quit_event() else { return 1 };
    event.set();
    // A versão 1.0.0 não escuta o aviso: ele continua sinalizado, e o instalador pede para a
    // pessoa fechar o app pela bandeja.
    let heard = !wait(event.raw(), 1500);
    let deadline = Instant::now() + Duration::from_secs(if heard { 45 } else { 0 });
    while Instant::now() < deadline {
        if !others() {
            return 0;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    1
}

// --------------------------------------------------------- lado worker

/// Confere que o executável é mesmo o WireSock de Arquivos de Programas: só administradores
/// escrevem lá, então um programa comum não consegue nos fazer elevar outro binário.
fn trusted_client(path: &Path) -> Option<PathBuf> {
    let real = plain_path(&fs::canonicalize(path).ok()?);
    let root = plain_path(&fs::canonicalize(program_files()?).ok()?);
    let inside = discord::in_scope(&real, &format!("{}\\", root.display()));
    let named = real.file_name().is_some_and(|n| n.eq_ignore_ascii_case(CLIENT_EXE));
    (inside && named).then_some(real)
}

/// `canonicalize` devolve `\\?\C:\...`, que o WireSock não entende.
fn plain_path(p: &Path) -> PathBuf {
    let s = p.display().to_string();
    PathBuf::from(s.strip_prefix(r"\\?\").unwrap_or(&s))
}

/// Abre o perfil impedindo alterações, confere o conteúdo e devolve o arquivo (que mantém a
/// trava enquanto existir) com o caminho real.
fn lock_profile(path: &Path) -> Option<(fs::File, PathBuf)> {
    let file = fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ.0).open(path).ok()?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut &file, &mut text).ok()?;
    wireguard::is_sanitized(&text).then(|| ())?;
    let real = locked_path(&file)?;
    Some((file, real))
}

/// O caminho sai do arquivo já aberto e conferido, não do nome: não há como trocá-lo no meio.
pub fn locked_path(file: &fs::File) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32768];
    let n = unsafe { GetFinalPathNameByHandleW(HANDLE(file.as_raw_handle()), &mut buf, FILE_NAME_NORMALIZED) };
    let real = String::from_utf16(buf.get(..n as usize).filter(|b| !b.is_empty())?).ok()?;
    Some(plain_path(Path::new(&real)))
}

struct Job(OwnedHandle);

impl Job {
    fn new() -> Option<Self> {
        unsafe {
            let job = Self(OwnedHandle::from_raw_handle(CreateJobObjectW(None, None).ok()?.0));
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                HANDLE(job.0.as_raw_handle()),
                JobObjectExtendedLimitInformation,
                &info as *const _ as _,
                size_of_val(&info) as u32,
            )
            .ok()?;
            Some(job)
        }
    }
    fn add(&self, child: &Child) -> bool {
        unsafe {
            AssignProcessToJobObject(HANDLE(self.0.as_raw_handle()), HANDLE(child.as_raw_handle())).is_ok()
        }
    }
}

fn spawn_client(client: &Path, profile: &Path, log: Option<&fs::File>, job: &Job) -> Option<Child> {
    let output = || log.and_then(|f| f.try_clone().ok()).map(Stdio::from).unwrap_or_else(Stdio::null);
    let mut child = Command::new(client)
        .arg("run")
        .arg("-config")
        .arg(profile)
        .args(["-log-level", "info", "-network-lock", "disabled"])
        .stdin(Stdio::null())
        .stdout(output())
        .stderr(output())
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .spawn()
        .ok()?;
    if !job.add(&child) {
        let _ = child.kill();
        return None;
    }
    Some(child)
}

/// Ponto de entrada do processo elevado: `<pid da interface> <id> <wiresock-client.exe> <pasta>`.
pub fn worker_main(args: &[String]) -> u32 {
    let [gui_pid, id, client, dir] = args else { return EXIT_BAD_ARGS };
    let (Ok(gui_pid), true) = (gui_pid.parse::<u32>(), valid_id(id)) else { return EXIT_BAD_ARGS };
    let Some(client) = trusted_client(Path::new(client)) else { return EXIT_BAD_CLIENT };
    if client_running() {
        return EXIT_ALREADY_RUNNING;
    }
    let gui = match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, gui_pid) } {
        Ok(h) => unsafe { OwnedHandle::from_raw_handle(h.0) },
        Err(_) => return EXIT_BAD_ARGS,
    };
    let (Ok(stop), Ok(reload)) = (Event::named(id, "stop"), Event::named(id, "reload")) else {
        return EXIT_BAD_ARGS;
    };
    // SECURITY_IDENTIFICATION: quem lê o pipe não pode agir com os nossos privilégios.
    let pipe = fs::OpenOptions::new().write(true).security_qos_flags(0x0001_0000).open(format!(r"\\.\pipe\PLB-{id}")).ok();
    let Some(job) = Job::new() else { return EXIT_SPAWN };

    let mut slot = 0;
    loop {
        let Some((_lock, profile)) = lock_profile(&slot_path(Path::new(dir), slot)) else {
            return EXIT_BAD_PROFILE;
        };
        let Some(mut child) = spawn_client(&client, &profile, pipe.as_ref(), &job) else { return EXIT_SPAWN };
        let handles = [
            stop.raw(),
            reload.raw(),
            HANDLE(gui.as_raw_handle()),
            HANDLE(child.as_raw_handle()),
        ];
        let woke = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let _ = child.kill();
        let _ = child.wait();
        match woke.0.wrapping_sub(WAIT_OBJECT_0.0) {
            1 => slot += 1,
            3 => return EXIT_CLIENT_DIED,
            _ => return 0,
        }
    }
}

// ------------------------------------------------------ prova da rota

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Exit {
    pub ip: String,
    pub country: String,
    /// O Discord respondeu por este caminho.
    pub discord: bool,
}

/// IP público e país vistos de fora. Só IPv4: é o que o túnel carrega.
pub fn public_exit(check_discord: bool) -> Option<Exit> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .ip_family(ureq::config::IpFamily::Ipv4Only)
        .http_status_as_error(false)
        .build()
        .into();
    let trace = agent
        .get("https://www.cloudflare.com/cdn-cgi/trace")
        .call()
        .ok()?
        .body_mut()
        .read_to_string()
        .ok()?;
    let (ip, country) = parse_trace(&trace)?;
    // Um "devagar" (429) ou uma recusa ainda provam que a rota chega ao Discord.
    let discord = check_discord
        && agent.get("https://discord.com/api/v9/gateway").call().is_ok_and(|r| r.status().as_u16() < 500);
    Some(Exit { ip, country, discord })
}

fn parse_trace(text: &str) -> Option<(String, String)> {
    let get = |key: &str| text.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
    let ip = get("ip=")?;
    ip.parse::<std::net::IpAddr>().ok()?;
    Some((ip.to_string(), get("loc=").unwrap_or("").to_string()))
}

/// Pasta que também entra no túnel, com uma cópia deste exe: um processo nosso passa pelo mesmo
/// caminho que o Discord vai usar, então dá para provar a rota ANTES de fechar o Discord.
pub fn probe_dir() -> PathBuf {
    data_dir().join("probe")
}

pub fn probe() -> Option<Exit> {
    let exe = probe_dir().join("plb-probe.exe");
    let current = std::env::current_exe().ok()?;
    let stamp = |p: &Path| fs::metadata(p).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    if stamp(&exe) != stamp(&current) {
        fs::create_dir_all(probe_dir()).ok()?;
        fs::copy(&current, &exe).ok()?;
    }
    let mut child = Command::new(&exe)
        .arg("--route-probe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .spawn()
        .ok()?;
    if unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), 15_000) } == WAIT_TIMEOUT {
        let _ = child.kill();
    }
    let out = child.wait_with_output().ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    Ok,
    /// Ainda não dá para dizer (sem resposta): vale tentar de novo.
    Wait(&'static str),
    /// Errado de um jeito que esperar não resolve.
    Bad(&'static str),
}

/// `before`: saída do PC antes do túnel. `outside`: saída agora, fora do túnel. `inside`: saída de
/// um processo dentro do túnel.
pub fn judge(before: Option<&Exit>, outside: Option<&Exit>, inside: Option<&Exit>) -> Verdict {
    let Some(inside) = inside else { return Verdict::Wait("A rota não respondeu.") };
    let same = |o: Option<&Exit>| o.is_some_and(|o| o.ip == inside.ip);
    if same(outside) {
        // Os dois saem pelo mesmo lugar: ou o túnel ainda não pegou, ou pegou o PC inteiro.
        return if before.is_some() && !same(before) {
            Verdict::Bad("O túnel pegou o computador inteiro em vez de só o Discord.")
        } else {
            Verdict::Wait("O tráfego ainda não está passando pelo túnel.")
        };
    }
    if outside.is_none() && before.is_none() {
        return Verdict::Wait("Sem internet para comparar a rota.");
    }
    if inside.country == "BR" {
        return Verdict::Bad("Esta rota sai pelo Brasil, onde o Go Live é bloqueado. Escolha outra.");
    }
    if !inside.discord {
        return Verdict::Wait("O Discord não respondeu por esta rota.");
    }
    Verdict::Ok
}

/// A rota em uso serve? Sair pelo Brasil nunca serve, mesmo com IP diferente do de antes: pode ser
/// o IP novo de casa, com o túnel sem filtrar.
pub fn healthy(inside: Option<&Exit>, direct: Option<&Exit>) -> bool {
    inside.is_some_and(|p| p.discord && p.country != "BR" && direct.is_none_or(|d| d.ip != p.ip))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Health {
    Good,
    /// Sem internet, ou o Discord fora do ar para todo mundo: a culpa não é da rota.
    Unknown,
    Dead,
}

fn assess(inside: Option<&Exit>, direct: Option<&Exit>, outside: impl FnOnce() -> Option<Exit>) -> Health {
    if healthy(inside, direct) {
        Health::Good
    } else if outside().is_some_and(|o| o.discord) {
        Health::Dead
    } else {
        Health::Unknown
    }
}

pub fn check_health(direct: Option<&Exit>) -> Health {
    assess(probe().as_ref(), direct, || public_exit(true))
}

pub struct RouteError {
    pub message: String,
    /// Nada respondeu por dentro do túnel.
    pub silent: bool,
    /// Tentar outra rota não adianta: o túnel morreu ou o app está saindo.
    pub fatal: bool,
}

/// Espera a rota funcionar de verdade, ou explica por que não funcionou.
pub fn verify(
    tunnel: &Tunnel,
    before: Option<&Exit>,
    limit: Duration,
    abort: &AtomicBool,
) -> Result<Exit, RouteError> {
    let fatal = |message: String| RouteError { message, silent: false, fatal: true };
    let deadline = Instant::now() + limit;
    loop {
        if abort.load(Ordering::SeqCst) {
            return Err(fatal("Ativação interrompida.".into()));
        }
        tunnel.check().map_err(fatal)?;
        std::thread::sleep(Duration::from_millis(1200));
        let (inside, outside) = std::thread::scope(|s| {
            let outside = s.spawn(|| public_exit(false));
            (probe(), outside.join().ok().flatten())
        });
        tunnel.check().map_err(fatal)?;
        let failed = |why: &str| RouteError { message: why.into(), silent: inside.is_none(), fatal: false };
        match judge(before, outside.as_ref(), inside.as_ref()) {
            Verdict::Ok => {
                let exit = inside.clone().expect("veredito Ok exige resposta");
                log("rota", format!("verificada: saída {} ({})", exit.ip, exit.country));
                return Ok(exit);
            }
            Verdict::Bad(why) => return Err(failed(why)),
            Verdict::Wait(why) if Instant::now() > deadline => return Err(failed(why)),
            Verdict::Wait(why) => log("rota", why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exit(ip: &str, country: &str, discord: bool) -> Exit {
        Exit { ip: ip.into(), country: country.into(), discord }
    }

    #[test]
    fn judge_only_accepts_a_real_per_app_tunnel() {
        let home = exit("1.1.1.1", "BR", false);
        let vpn = exit("2.2.2.2", "US", true);
        let h = Some(&home);
        assert_eq!(judge(h, h, Some(&vpn)), Verdict::Ok);
        assert!(matches!(judge(h, h, None), Verdict::Wait(_)));
        assert!(matches!(judge(h, h, Some(&exit("1.1.1.1", "BR", true))), Verdict::Wait(_)));
        assert!(matches!(judge(h, Some(&vpn), Some(&vpn)), Verdict::Bad(_)), "PC inteiro na VPN");
        assert!(matches!(judge(h, h, Some(&exit("3.3.3.3", "BR", true))), Verdict::Bad(_)));
        assert!(matches!(judge(h, h, Some(&exit("2.2.2.2", "US", false))), Verdict::Wait(_)));
    }

    #[test]
    fn home_ip_change_is_not_blamed_on_the_tunnel_when_measured_again() {
        let new_home = exit("9.9.9.9", "BR", true);
        // Sonda antes de o túnel pegar, comparada com a saída medida agora: só esperar.
        assert!(matches!(judge(Some(&new_home), Some(&new_home), Some(&new_home)), Verdict::Wait(_)));
    }

    #[test]
    fn health_catches_leaks_and_forgives_outages() {
        let home = exit("1.1.1.1", "BR", true);
        let vpn = exit("2.2.2.2", "US", true);
        let online = || Some(exit("1.1.1.1", "BR", true));
        assert_eq!(assess(Some(&vpn), Some(&home), online), Health::Good);
        assert_eq!(assess(Some(&exit("9.9.9.9", "BR", true)), Some(&home), online), Health::Dead, "IP novo de casa");
        assert_eq!(assess(Some(&exit("9.9.9.9", "BR", true)), None, online), Health::Dead, "sem medida anterior");
        assert_eq!(assess(None, Some(&home), online), Health::Dead);
        assert_eq!(assess(None, Some(&home), || None), Health::Unknown, "sem internet");
        let outage = || Some(exit("1.1.1.1", "BR", false));
        assert_eq!(assess(Some(&exit("2.2.2.2", "US", false)), Some(&home), outage), Health::Unknown, "Discord fora do ar");
    }

    #[test]
    fn reads_real_file_versions() {
        assert!(file_version(&system32("cmd.exe")) >= [6, 0, 0, 0]);
        assert_eq!(file_version(Path::new("nada.exe")), [0; 4]);
        assert!([3, 10, 0, 0] > GOOD_VERSION);
    }

    #[test]
    fn trace_is_parsed_and_garbage_is_refused() {
        assert_eq!(parse_trace("fl=1\nip=1.2.3.4\nloc=US\n"), Some(("1.2.3.4".into(), "US".into())));
        assert_eq!(parse_trace("<html>portal do hotel</html>"), None);
        assert_eq!(parse_trace("ip=<script>\nloc=US"), None);
    }

    #[test]
    fn worker_refuses_untrusted_input() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let id = "0123456789abcdef0123456789abcdef";
        assert_eq!(worker_main(&a(&["1"])), EXIT_BAD_ARGS);
        assert_eq!(worker_main(&a(&["1", r"..\..\x", "c", "d"])), EXIT_BAD_ARGS);
        let cmd = r"C:\Windows\System32\cmd.exe";
        assert_eq!(worker_main(&a(&["1", id, cmd, "d"])), EXIT_BAD_CLIENT);
    }

    #[test]
    fn locked_profile_cannot_be_swapped_while_in_use() {
        let path = std::env::temp_dir().join(format!("plb-lock-{}.conf", std::process::id()));
        let key = "dQL3GTtbIcz8OhVTFpYTQd+//OcqOYg6LAFOfel2VBw=";
        let conf = format!("[Interface]\nPrivateKey = {key}\nAddress = 10.2.0.2/32\n[Peer]\nPublicKey = {key}\nEndpoint = 1.2.3.4:51820\n");
        fs::write(&path, &conf).unwrap();
        assert!(lock_profile(&path).is_none(), "perfil sem AllowedApps não pode subir");
        fs::write(&path, wireguard::for_wiresock(&conf, &[r"C:\x\y\".into()]).unwrap()).unwrap();
        let locked = lock_profile(&path).unwrap();
        assert!(locked.1.is_file() && !locked.1.display().to_string().starts_with(r"\\"));
        assert!(fs::write(&path, "PostUp = calc").is_err());
        assert!(fs::read_to_string(&path).is_ok(), "o WireSock precisa conseguir ler");
        drop(locked);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn closing_the_job_kills_the_client() {
        let job = Job::new().unwrap();
        let mut child = Command::new(system32("ping.exe"))
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .spawn()
            .unwrap();
        assert!(job.add(&child));
        drop(job);
        assert!(wait(HANDLE(child.as_raw_handle()), 5_000));
        let _ = child.wait();
    }
}
