//! Cliente da API do Proton VPN: login (SRP), sessão, certificado e catálogo de servidores.
//! Porta em Rust do auxiliar Go `proton-confgen` do projeto original. A senha só existe dentro de
//! `login`; em disco fica apenas a sessão, cifrada pelo Windows (DPAPI) para este usuário.

use crate::util::{data_dir, log, write_atomic};
use base64::{engine::general_purpose::STANDARD, Engine};
use ed25519_dalek::{
    pkcs8::{spki::der::pem::LineEnding, EncodePublicKey},
    SigningKey,
};
use proton_srp::{RPGPVerifier, SRPAuth, SRPProofB64, SrpHashVersion};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha512};
use std::{fs, path::PathBuf, sync::Mutex, time::Duration};
use windows::Win32::{
    Foundation::{LocalFree, HLOCAL},
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};

pub const API: &str = "https://vpn-api.proton.me";
/// A API recusa (HTTP 422, código 5003) identificadores que não conhece; este é o mesmo do original.
const APP_VERSION: &str = "linux-vpn-gui@6.1.2+x86-64";
const USER_AGENT: &str = "ProtonVPN/6.1.2 (Linux; ubuntu/26.04)";
const CERT_MINUTES: i64 = 365 * 24 * 60;

#[derive(Debug, Clone, PartialEq)]
pub struct ApiError {
    /// Código que a interface entende (INVALID_CREDENTIALS, NETWORK_ERROR...).
    pub code: &'static str,
    pub message: String,
    /// Preenchido quando a Proton pede CAPTCHA.
    pub captcha_token: Option<String>,
    /// O CAPTCHA foi pedido já em `/auth/info`, antes da senha.
    pub before_password: bool,
}

/// Respostas de CAPTCHA, uma por etapa: a resposta vale uma vez, então só vai no pedido que a exigiu.
#[derive(Default)]
pub struct Captcha {
    info: Option<String>,
    auth: Option<String>,
}

impl Captcha {
    pub fn answer(&mut self, error: &ApiError, token: String) {
        if error.before_password {
            self.info = Some(token);
        } else {
            self.auth = Some(token);
        }
    }

    fn headers(token: &mut Option<String>) -> Vec<(&'static str, String)> {
        token.take().map_or(Vec::new(), |t| {
            vec![
                ("x-pm-human-verification-token", t),
                ("x-pm-human-verification-token-type", "captcha".to_string()),
            ]
        })
    }
}

impl ApiError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), captcha_token: None, before_password: false }
    }
    pub fn retryable(&self) -> bool {
        matches!(self.code, "NETWORK_ERROR" | "TIMEOUT" | "SERVER_ERROR" | "APP_VERSION_UNSUPPORTED")
    }
}
impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
type Result<T> = std::result::Result<T, ApiError>;

// -------------------------------------------------------------- sessão

#[derive(Clone, Serialize, Deserialize, Default)]
pub struct Session {
    pub username: String,
    access_token: String,
    refresh_token: String,
    uid: String,
    /// Semente Ed25519. Uma só por conta: cada chave nova ocuparia mais uma vaga de dispositivo.
    key_seed: String,
    cert_expires: i64,
}

impl Session {
    /// Chave WireGuard (X25519) derivada da Ed25519 registrada na Proton, como no go-vpn-lib.
    pub fn wireguard_key(&self) -> Result<String> {
        Ok(STANDARD.encode(x25519_from_ed25519(&self.signing_key()?)))
    }

    fn signing_key(&self) -> Result<SigningKey> {
        let seed: [u8; 32] = STANDARD
            .decode(&self.key_seed)
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| ApiError::new("INVALID_SESSION", "A chave da sessão está danificada. Entre de novo."))?;
        Ok(SigningKey::from_bytes(&seed))
    }
}

fn x25519_from_ed25519(key: &SigningKey) -> [u8; 32] {
    let hash = Sha512::digest(key.to_bytes());
    let mut k: [u8; 32] = hash[..32].try_into().expect("32 bytes");
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;
    k
}

fn session_path() -> PathBuf {
    data_dir().join("proton-session.bin")
}

/// Cifra ou decifra com a conta do Windows em uso (DPAPI).
pub fn dpapi(data: &[u8], protect: bool) -> Option<Vec<u8>> {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if protect {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
        .ok()?;
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(out.pbData as *mut _)));
        Some(bytes)
    }
}

pub fn load_session() -> Option<Session> {
    serde_json::from_slice(&dpapi(&fs::read(session_path()).ok()?, false)?).ok()
}

fn save_session(s: &Session) -> Result<()> {
    let fail = || ApiError::new("SESSION_PERSISTENCE", "Não foi possível guardar a sessão Proton neste computador.");
    let sealed = dpapi(&serde_json::to_vec(s).map_err(|_| fail())?, true).ok_or_else(fail)?;
    write_atomic(&session_path(), &sealed).map_err(|_| fail())
}

pub fn logout() {
    if let Some(s) = load_session() {
        // Melhor esforço: revoga no servidor; localmente a sessão some de qualquer forma.
        let _ = request::<Value>("DELETE", "/auth", None, Some(&s), &[]);
    }
    let _ = fs::remove_file(session_path());
}

// ---------------------------------------------------------------- HTTP

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .https_only(true)
        .build()
        .into()
}

fn request<T: DeserializeOwned>(
    method: &str,
    path: &str,
    body: Option<&Value>,
    session: Option<&Session>,
    extra: &[(&str, String)],
) -> Result<T> {
    let mut req = ureq::http::Request::builder()
        .method(method)
        .uri(format!("{API}{path}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json")
        .header("x-pm-appversion", APP_VERSION)
        .header("User-Agent", USER_AGENT);
    if let Some(s) = session {
        req = req.header("Authorization", format!("Bearer {}", s.access_token)).header("x-pm-uid", &s.uid);
    }
    for (k, v) in extra {
        req = req.header(*k, v);
    }
    let text = body.map(|b| b.to_string()).unwrap_or_default();
    let req = req.body(text).map_err(|e| ApiError::new("NETWORK_ERROR", e.to_string()))?;
    let mut res = agent().run(req).map_err(|e| match e {
        ureq::Error::Timeout(_) => ApiError::new("TIMEOUT", "A Proton demorou demais para responder."),
        _ => ApiError::new("NETWORK_ERROR", "Sem conexão com a Proton. Confira a internet e tente de novo."),
    })?;
    let status = res.status().as_u16();
    // O catálogo completo passa de 10 MB, o limite padrão do ureq.
    let value: Value = res
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_json()
        .map_err(|_| classify(status, &Value::Null))?;
    let code = value["Code"].as_i64().unwrap_or(0);
    if status >= 400 || !matches!(code, 0 | 1000 | 1001) {
        return Err(classify(status, &value));
    }
    serde_json::from_value(value)
        .map_err(|_| ApiError::new("SERVER_ERROR", "A Proton respondeu em um formato inesperado."))
}

fn classify(status: u16, body: &Value) -> ApiError {
    let code = body["Code"].as_i64().unwrap_or(0);
    let text = body["Error"].as_str().unwrap_or("").trim();
    let said = |fallback: &str| if text.is_empty() { fallback.to_string() } else { text.to_string() };
    match code {
        9001 => ApiError {
            code: "CAPTCHA_REQUIRED",
            message: "A Proton pediu uma verificação humana.".into(),
            captcha_token: body["Details"]["HumanVerificationToken"].as_str().map(str::to_string),
            before_password: false,
        },
        12087 => ApiError::new("CAPTCHA_INVALID", "A verificação humana expirou. Tente de novo."),
        5001 | 5003 | 5005 => ApiError::new(
            "APP_VERSION_UNSUPPORTED",
            "A Proton deixou de aceitar esta versão do cliente. É preciso atualizar o PhoenixLiveBypass.",
        ),
        8002 => ApiError::new("INVALID_CREDENTIALS", "Usuário ou senha incorretos."),
        10002 => ApiError::new("INVALID_CREDENTIALS", "Esta conta Proton foi excluída."),
        10003 => ApiError::new("INVALID_CREDENTIALS", "Esta conta Proton está desativada."),
        _ => match status {
            401 => ApiError::new("INVALID_SESSION", "A sessão Proton expirou. Entre de novo."),
            403 => ApiError::new("INVALID_SESSION", said("A Proton recusou a sessão. Entre de novo.")),
            429 => ApiError::new("SERVER_ERROR", "Muitas tentativas. Espere alguns minutos."),
            500.. => ApiError::new("SERVER_ERROR", "A Proton está com problemas agora. Tente mais tarde."),
            _ => ApiError::new(
                "SERVER_ERROR",
                said(&format!("A Proton recusou o pedido (HTTP {status}, código {code}).")),
            ),
        },
    }
}

// --------------------------------------------------------------- login

#[derive(Deserialize, Default)]
struct TwoFa {
    #[serde(rename = "Enabled", default)]
    enabled: i64,
    #[serde(rename = "TOTP", default)]
    totp: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AuthInfo {
    version: u8,
    modulus: String,
    server_ephemeral: String,
    salt: String,
    #[serde(rename = "SRPSession")]
    srp_session: String,
    #[serde(rename = "2FA", default)]
    two_fa: TwoFa,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct AuthResponse {
    access_token: String,
    refresh_token: String,
    #[serde(rename = "UID")]
    uid: String,
    #[serde(default)]
    server_proof: String,
    #[serde(default)]
    scopes: Vec<String>,
}

fn srp_proofs(username: &str, password: &str, info: &AuthInfo) -> Result<SRPProofB64> {
    let bad = || ApiError::new("SERVER_ERROR", "A Proton enviou um desafio de login inválido.");
    let version = SrpHashVersion::try_from(info.version).map_err(|_| bad())?;
    // `RPGPVerifier` confere a assinatura PGP do módulo: um servidor falso não consegue trocá-lo.
    let auth = SRPAuth::new(
        &RPGPVerifier::default(),
        Some(username),
        password,
        version,
        &info.salt,
        &info.modulus,
        &info.server_ephemeral,
    )
    .map_err(|_| bad())?;
    Ok(auth.generate_proofs().map_err(|_| bad())?.into())
}

pub fn login(username: &str, password: &str, code: Option<&str>, captcha: &mut Captcha) -> Result<()> {
    let code = code.map(str::trim).filter(|c| !c.is_empty());
    if code.is_some_and(|c| c.len() != 6 || !c.bytes().all(|b| b.is_ascii_digit())) {
        return Err(ApiError::new("TWO_FACTOR_INVALID", "O código 2FA tem 6 números."));
    }
    let need_code = || ApiError::new("TWO_FACTOR_REQUIRED", "Digite o código do seu autenticador.");
    let hv = Captcha::headers(&mut captcha.info);
    let info: AuthInfo = request("POST", "/auth/info", Some(&json!({ "Username": username })), None, &hv)
        .map_err(|e| ApiError { before_password: true, ..e })?;
    if info.two_fa.enabled == 1 && info.two_fa.totp == 1 && code.is_none() {
        return Err(need_code());
    }
    let proofs = srp_proofs(username, password, &info)?;
    let mut body = json!({
        "Username": username,
        "ClientEphemeral": proofs.client_ephemeral,
        "ClientProof": proofs.client_proof,
        "SRPSession": info.srp_session,
    });
    if let Some(c) = code {
        body["TwoFactorCode"] = json!(c);
    }
    let hv = Captcha::headers(&mut captcha.auth);
    let auth: AuthResponse = request("POST", "/auth", Some(&body), None, &hv)?;
    if !proofs.compare_server_proof(&auth.server_proof) {
        return Err(ApiError::new("SERVER_ERROR", "O servidor não provou ser a Proton. Login cancelado."));
    }
    let mut session = Session {
        username: username.to_string(),
        access_token: auth.access_token,
        refresh_token: auth.refresh_token,
        uid: auth.uid,
        key_seed: STANDARD.encode(rand::random::<[u8; 32]>()),
        cert_expires: 0,
    };
    let has = |scope: &str| auth.scopes.iter().any(|s| s == scope);
    if !has("vpn") {
        if !has("twofactor") {
            return Err(ApiError::new("INVALID_CREDENTIALS", "Esta conta não tem acesso ao Proton VPN."));
        }
        let c = code.ok_or_else(need_code)?;
        request::<Value>("POST", "/auth/2fa", Some(&json!({ "TwoFactorCode": c })), Some(&session), &[]).map_err(
            |e| if e.retryable() { e } else { ApiError::new("TWO_FACTOR_INVALID", "Código 2FA incorreto.") },
        )?;
    }
    // Entrar de novo na mesma conta mantém a chave já registrada.
    if let Some(old) = load_session().filter(|o| o.username.eq_ignore_ascii_case(username)) {
        session.key_seed = old.key_seed;
        session.cert_expires = old.cert_expires;
    }
    save_session(&session)?;
    log("proton", "login concluído");
    Ok(())
}

/// Um refresh token só vale uma vez: renovações simultâneas derrubariam a sessão.
static REFRESH: Mutex<()> = Mutex::new(());

fn refresh(stale: &Session) -> Result<Session> {
    let _guard = REFRESH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(now) = load_session().filter(|s| s.access_token != stale.access_token) {
        return Ok(now); // outra thread já renovou
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Tokens {
        access_token: String,
        refresh_token: String,
        #[serde(rename = "UID", default)]
        uid: String,
    }
    let body = json!({
        "ResponseType": "token", "GrantType": "refresh_token",
        "RefreshToken": stale.refresh_token, "RedirectURI": "http://protonmail.ch",
    });
    let t: Tokens = request("POST", "/auth/refresh", Some(&body), Some(stale), &[]).map_err(|e| {
        // Só uma recusa explícita encerra a sessão; queda de rede não.
        if e.retryable() { e } else { ApiError::new("INVALID_SESSION", "A sessão Proton expirou. Entre de novo.") }
    })?;
    let mut s = stale.clone();
    s.access_token = t.access_token;
    s.refresh_token = t.refresh_token;
    if !t.uid.is_empty() {
        s.uid = t.uid;
    }
    save_session(&s)?;
    Ok(s)
}

/// Pedido autenticado: em 401/403, renova a sessão uma vez e repete.
fn authed<T: DeserializeOwned>(method: &str, path: &str, body: Option<&Value>) -> Result<T> {
    let s = load_session().ok_or_else(|| ApiError::new("INVALID_SESSION", "Entre com a sua conta Proton."))?;
    match request(method, path, body, Some(&s), &[]) {
        Err(e) if e.code == "INVALID_SESSION" => {
            let s = refresh(&s)?;
            request(method, path, body, Some(&s), &[])
        }
        other => other,
    }
}

// ---------------------------------------------------- conta e catálogo

#[derive(Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Plan {
    #[serde(default)]
    pub plan_name: Option<String>,
    #[serde(default)]
    pub plan_title: Option<String>,
    /// Sem este campo o plano é DESCONHECIDO, e não grátis.
    pub max_tier: i64,
}

pub fn plan() -> Result<Plan> {
    let v: Value = authed("GET", "/vpn/v2", None)?;
    serde_json::from_value(v["VPN"].clone())
        .map_err(|_| ApiError::new("SERVER_ERROR", "A Proton não informou o plano da conta."))
}

#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Logical {
    pub name: String,
    pub exit_country: String,
    pub region: Option<String>,
    pub city: Option<String>,
    pub tier: i64,
    pub features: i64,
    pub score: f64,
    pub load: i64,
    pub status: i64,
    pub servers: Vec<Physical>,
}

#[derive(Clone, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Physical {
    #[serde(rename = "EntryIP")]
    pub entry_ip: String,
    pub status: i64,
    #[serde(rename = "X25519PublicKey")]
    pub public_key: Option<String>,
    pub services_down_reason: Option<String>,
}

pub fn logicals() -> Result<Vec<Logical>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Catalog {
        logical_servers: Vec<Logical>,
    }
    Ok(authed::<Catalog>("GET", "/vpn/v1/logicals", None)?.logical_servers)
}

/// Garante que a chave desta sessão está registrada e devolve a chave WireGuard privada.
pub fn ensure_certificate(renew: bool) -> Result<String> {
    let s = load_session().ok_or_else(|| ApiError::new("INVALID_SESSION", "Entre com a sua conta Proton."))?;
    let now = chrono::Utc::now().timestamp();
    if !renew && s.cert_expires > now + 24 * 3600 {
        return s.wireguard_key();
    }
    let pem = s
        .signing_key()?
        .verifying_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|_| ApiError::new("INVALID_SESSION", "Chave da sessão inválida."))?;
    let mut body = json!({
        "ClientPublicKey": pem,
        "ClientPublicKeyMode": "EC",
        "Mode": "persistent",
        "DeviceName": "PhoenixLiveBypass",
        "Duration": format!("{CERT_MINUTES} min"),
        "Features": { "NetShieldLevel": 0, "RandomNAT": true, "PortForwarding": false, "SplitTCP": true },
    });
    if s.cert_expires > 0 {
        body["Renew"] = json!(true);
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Cert {
        expiration_time: i64,
    }
    let mut issued: Result<Cert> = authed("POST", "/vpn/v1/certificate", Some(&body));
    // Um certificado removido no painel da Proton não pode ser renovado: pede outro para a chave.
    if body["Renew"] == true && issued.as_ref().is_err_and(|e| e.code == "SERVER_ERROR") {
        body["Renew"] = json!(false);
        issued = authed("POST", "/vpn/v1/certificate", Some(&body));
    }
    let cert = issued?;
    // `authed` pode ter renovado os tokens: grava em cima da versão atual, não da antiga.
    let mut s = load_session().unwrap_or(s);
    s.cert_expires = cert.expiration_time;
    save_session(&s)?;
    log("proton", "certificado registrado");
    s.wireguard_key()
}

pub fn wireguard_conf(private_key: &str, public_key: &str, entry_ip: &str) -> String {
    format!(
        "[Interface]\nPrivateKey = {private_key}\nAddress = 10.2.0.2/32\nDNS = 10.2.0.1\n\n\
         [Peer]\nPublicKey = {public_key}\nAllowedIPs = 0.0.0.0/0, ::/0\n\
         Endpoint = {entry_ip}:51820\nPersistentKeepalive = 10\n"
    )
}

/// Aceita só a resposta ao desafio de CAPTCHA que nós pedimos.
pub fn valid_captcha(challenge: &str, answer: &str) -> bool {
    answer.len() <= 8192
        && answer.strip_prefix(challenge).and_then(|r| r.strip_prefix(':')).is_some_and(|s| !s.is_empty())
        && answer.bytes().all(|b| (0x21..0x7f).contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proton_srp::{SRPVerifierB64, ServerClientProof, ServerClientVerifier, ServerInteraction};

    // Módulo público com assinatura real da Proton (exemplo da crate proton-srp).
    const MODULUS: &str = "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nW2z5HBi8RvsfYzZTS7qBaUxxPhsfHJFZpu3Kd6s1JafNrCCH9rfvPLrfuqocxWPgWDH2R8neK7PkNvjxto9TStuY5z7jAzWRvFWN9cQhAKkdWgy0JY6ywVn22+HFpF4cYesHrqFIKUPDMSSIlWjBVmEJZ/MusD44ZT29xcPrOqeZvwtCffKtGAIjLYPZIEbZKnDM1Dm3q2K/xS5h+xdhjnndhsrkwm9U9oyA2wxzSXFL+pdfj2fOdRwuR5nW0J2NFrq3kJjkRmpO/Genq1UW+TEknIWAb6VzJJJA244K/H8cnSx2+nSNZO3bbo6Ys228ruV9A8m6DhxmS+bihN3ttQ==\n-----BEGIN PGP SIGNATURE-----\nVersion: ProtonMail\nComment: https://protonmail.com\n\nwl4EARYIABAFAlwB1j0JEDUFhcTpUY8mAAD8CgEAnsFnF4cF0uSHKkXa1GIa\nGO86yMV4zDZEZcDSJo0fgr8A/AlupGN9EdHlsrZLmTA1vhIx+rOgxdEff28N\nkvNM7qIK\n=q6vu\n-----END PGP SIGNATURE-----";

    fn info(modulus: &str, salt: &str, ephemeral: &str) -> AuthInfo {
        AuthInfo {
            version: 4,
            modulus: modulus.into(),
            salt: salt.into(),
            server_ephemeral: ephemeral.into(),
            srp_session: String::new(),
            two_fa: TwoFa::default(),
        }
    }

    /// Login completo contra o lado servidor da própria crate da Proton.
    fn exchange(typed: &str) -> bool {
        let v = RPGPVerifier::default();
        let stored: SRPVerifierB64 = SRPAuth::generate_verifier(&v, "senha certa", None, MODULUS).unwrap().into();
        let verifier = ServerClientVerifier::try_from(&stored).unwrap();
        let mut server = ServerInteraction::new_with_modulus_extractor(&v, MODULUS, &verifier).unwrap();
        let challenge = server.generate_challenge().encode_b64();
        let proofs = srp_proofs("fulano", typed, &info(MODULUS, &stored.salt, &challenge)).unwrap();
        match server.verify_proof(&ServerClientProof::try_from(&proofs).unwrap()) {
            Ok(p) => proofs.compare_server_proof(&p.encode_b64()),
            Err(_) => false,
        }
    }

    #[test]
    fn srp_login_accepts_the_right_password_only() {
        assert!(exchange("senha certa"));
        assert!(!exchange("senha errada"));
    }

    #[test]
    fn tampered_modulus_is_rejected() {
        let ephemeral = STANDARD.encode([7u8; 256]);
        let salt = STANDARD.encode([1u8; 10]);
        assert!(srp_proofs("a", "b", &info(MODULUS, &salt, &ephemeral)).is_ok());
        assert!(srp_proofs("a", "b", &info(&MODULUS.replace("W2z5HBi8", "W2z5HBi9"), &salt, &ephemeral)).is_err());
    }

    /// Conferência por um caminho independente: a pública X25519 derivada da nossa chave tem de ser
    /// o ponto Ed25519 registrado na Proton, convertido para a forma de Montgomery.
    #[test]
    fn wireguard_key_matches_the_registered_ed25519_key() {
        for seed in [[0u8; 32], [1; 32], [0xab; 32]] {
            let key = SigningKey::from_bytes(&seed);
            let secret = x25519_dalek::StaticSecret::from(x25519_from_ed25519(&key));
            let public = x25519_dalek::PublicKey::from(&secret);
            assert_eq!(public.as_bytes(), key.verifying_key().to_montgomery().as_bytes());
        }
    }

    #[test]
    fn only_explicit_rejection_ends_the_session() {
        for status in [429, 500, 502, 503] {
            assert!(classify(status, &Value::Null).retryable(), "{status}");
        }
        assert!(classify(422, &json!({"Code": 5003})).retryable());
        assert_eq!(classify(401, &Value::Null).code, "INVALID_SESSION");
        assert_eq!(classify(422, &json!({"Code": 8002})).code, "INVALID_CREDENTIALS");
        let hv = classify(422, &json!({"Code": 9001, "Details": {"HumanVerificationToken": "abc"}}));
        assert_eq!(hv.captcha_token.as_deref(), Some("abc"));
    }

    #[test]
    fn captcha_must_answer_our_challenge() {
        assert!(valid_captcha("abc", "abc:solucao"));
        for bad in ["abc", "abc:", "xyz:solucao", "abcd:solucao", "abc:a\r\nHost: x"] {
            assert!(!valid_captcha("abc", bad), "{bad}");
        }
    }

    #[test]
    fn captcha_answer_goes_only_to_the_step_that_asked_and_only_once() {
        let mut c = Captcha::default();
        let early = ApiError { before_password: true, ..ApiError::new("CAPTCHA_REQUIRED", "") };
        c.answer(&early, "a:1".into());
        assert!(Captcha::headers(&mut c.auth).is_empty());
        assert_eq!(Captcha::headers(&mut c.info)[0].1, "a:1");
        assert!(Captcha::headers(&mut c.info).is_empty());
        c.answer(&ApiError::new("CAPTCHA_REQUIRED", ""), "b:2".into());
        assert_eq!(Captcha::headers(&mut c.auth)[0].1, "b:2");
    }

    #[test]
    fn dpapi_round_trip() {
        let sealed = dpapi(b"segredo", true).unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"segredo"));
        assert_eq!(dpapi(&sealed, false).unwrap(), b"segredo");
    }

    /// Conversa com a API de verdade, sem conta: prova que ela aceita nossos cabeçalhos e que o
    /// módulo que ela envia hoje passa na verificação. `cargo test -- --ignored`
    #[test]
    #[ignore = "usa a rede"]
    fn live_api_accepts_our_client() {
        let r: Result<AuthInfo> =
            request("POST", "/auth/info", Some(&json!({ "Username": "usuario-inexistente-0001" })), None, &[]);
        let info = r.unwrap_or_else(|e| panic!("{e:?}"));
        srp_proofs("usuario-inexistente-0001", "x", &info).unwrap();
    }
}
