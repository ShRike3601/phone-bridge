//! Shared code for the `phone-bridge` CLI and the background daemon.
//! Security model: the phone pins the laptop's self-signed cert (SHA-256 fingerprint from the
//! pairing QR) and sends a bearer token the laptop handed out during pairing. Only token hashes
//! are stored on disk. Files are served only from the configured roots.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{Query, Request},
    http::{header::AUTHORIZATION, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

pub const SERVICE_TYPE: &str = "_phonebridge._tcp.local.";
pub const PAIR_SECONDS: u64 = 300;
pub const LATEST_ANDROID_CODE: u32 = 17;
pub const LATEST_ANDROID_VERSION: &str = "1.6.1";
pub const MAX_UPLOAD_BYTES: u64 = 10 * 1024 * 1024 * 1024; // 10 GiB safety cap against runaway uploads
pub const ANDROID_APK_URL: &str = "https://github.com/ShRike3601/phone-bridge/releases/latest/download/PhoneBridgeLink.apk";

pub mod cam;
mod desk;
pub mod explorer;
pub mod feedback;
pub mod mic;
mod notes;
mod outbox;
mod panel;
pub mod pfs;
pub mod tailscale;
pub mod transfers;
pub use outbox::{ring_phone, send_from_explorer};
mod screen;
pub use screen::VIEWER_PORT;
mod shellthumb;
pub mod tray;
mod usb;
pub mod wifidirect;
mod window;

pub fn state_dir() -> PathBuf {
    static DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
        let d = base.join("phone-bridge");
        let _ = fs::create_dir_all(&d);
        d
    })
    .clone()
}

/// This PC's reachable IPv4 addresses: home/office LAN first, then VPNs and Tailscale (`100.64.0.0/10`).
/// Skips loopback, APIPA (`169.254.0.0/16`), and local-only `vEthernet` switches (WSL/Hyper-V) that
/// stall phone pairing for seconds before timing out.
pub fn local_ipv4s() -> Result<Vec<String>, String> {
    let mut addrs: Vec<(u8, String)> = if_addrs::get_if_addrs()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|i| {
            let std::net::IpAddr::V4(v4) = i.ip() else { return None };
            if v4.is_loopback() || v4.is_link_local() || i.name.starts_with("vEthernet") {
                return None;
            }
            Some((ipv4_rank(v4), v4.to_string()))
        })
        .collect();
    addrs.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    addrs.dedup_by(|a, b| a.1 == b.1);
    Ok(addrs.into_iter().map(|(_, s)| s).collect())
}

fn ipv4_rank(v4: std::net::Ipv4Addr) -> u8 {
    let [a, b, ..] = v4.octets();
    match (a, b) {
        (192, 168) => 0,
        (10, _) => 0,
        (172, 16..=31) => 1,
        (100, 64..=127) => 2, // Tailscale CGNAT range
        _ => 3,
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn log(msg: &str) {
    let p = state_dir().join("daemon.log");
    if fs::metadata(&p).is_ok_and(|m| m.len() > 1_000_000) {
        let _ = fs::rename(&p, state_dir().join("daemon.old.log")); // capped: anyone on the network can add lines
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{} {msg}", now());
    }
}

/// Opens a loopback page as its own app-style window (Edge `--app`: no tabs or address bar);
/// falls back to the default browser if Edge is missing.
pub fn open_window(url: &str) {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let edge = ["ProgramFiles(x86)", "ProgramFiles"]
        .iter()
        .filter_map(|v| std::env::var_os(v))
        .map(|d| PathBuf::from(d).join(r"Microsoft\Edge\Application\msedge.exe"))
        .find(|p| p.is_file());
    let r = match edge {
        Some(e) => std::process::Command::new(e).arg(format!("--app={url}")).creation_flags(NO_WINDOW).spawn(),
        None => std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", url]).creation_flags(NO_WINDOW).spawn(),
    };
    if r.is_err() {
        log("could not open the screen viewer");
    }
}

/// Windows toast through the built-in PowerShell notifier, so no extra dependency. The text is
/// filtered to plain characters because it is embedded in a script.
pub fn notify(title: &str, body: &str) {
    let clean = |s: &str| s.chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    if let Err(e) = notes::show(&clean(title), &clean(body)) {
        log(&format!("toast failed: {e}"));
    }
}

/// Installed from the Microsoft Store (MSIX): Windows starts it at sign-in (its StartupTask) and
/// shows its toasts under its own name. Otherwise it is the `phone-bridge install` copy.
pub fn packaged() -> bool {
    static P: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *P.get_or_init(|| windows::ApplicationModel::Package::Current().is_ok())
}

/// The package was started by Windows at sign-in (stays in the background), not from the Start menu.
pub fn started_at_sign_in() -> bool {
    use windows::ApplicationModel::{Activation::ActivationKind, AppInstance};
    AppInstance::GetActivatedEventArgs().and_then(|a| a.Kind()).is_ok_and(|k| k == ActivationKind::StartupTask)
}

fn startup_task() -> windows::core::Result<windows::ApplicationModel::StartupTask> {
    windows::ApplicationModel::StartupTask::GetAsync(&windows::core::HSTRING::from("PhoneBridge"))?.join()
}

/// While true (Bridge turned off), phones get 503 (not 401, which tells them to pair again)
/// and open `/events` streams end, so nothing reaches this PC until turned back on.
pub fn paused() -> &'static tokio::sync::watch::Sender<bool> {
    static P: std::sync::OnceLock<tokio::sync::watch::Sender<bool>> = std::sync::OnceLock::new();
    P.get_or_init(|| tokio::sync::watch::channel(false).0)
}

/// Reopens the screen-share viewer of the current share (`phone-bridge view`, tray).
pub fn open_viewer() -> Result<(), String> {
    let url = fs::read_to_string(state_dir().join("viewer.url")).map_err(|_| "no screen share yet since this PC started".to_string())?;
    if !url.starts_with("http://127.0.0.1:") {
        return Err("viewer.url looks wrong; start a new share from the phone".into());
    }
    open_window(&url);
    Ok(())
}

/// A one-time pairing code (5 minutes, one use) and the link the phone opens for it, as text and QR.
/// The link holds the code and the Wi-Fi Direct passphrase: shown on this screen only, never logged.
pub fn new_pairing() -> Result<(String, String), String> {
    let cfg = Config::load()?;
    let id = identity()?;
    let token = random_token();
    let pending = Pending { token_hash: hash(&token), expires: now() + PAIR_SECONDS };
    fs::write(state_dir().join("pending.json"), serde_json::to_string(&pending).unwrap()).map_err(|e| e.to_string())?;
    // Let a brand-new phone pair over Wi-Fi Direct too if no router or hotspot LAN is reachable.
    wifidirect::ensure_for_pairing();
    // The group address only answers once the phone has joined the group: that comes via `w`/`k` instead.
    let group = wifidirect::group_ipv4();
    let hosts: Vec<String> = local_ipv4s()?.into_iter().filter(|h| Some(h) != group.as_ref()).collect();
    let link = pair_link_with_bssid(&hosts, cfg.port, &fingerprint(&id.cert), &token, &wifidirect::creds()?, wifidirect::bssid().as_deref());
    let svg = qrcode::QrCode::new(&link).map_err(|e| e.to_string())?.render::<qrcode::render::svg::Color>().min_dimensions(320, 320).build();
    Ok((link, svg))
}

/// SSID and passphrase are letters, digits and `-` only (see `wifidirect::creds`): no URL escaping needed.
pub fn pair_link(hosts: &[String], port: u16, fp: &str, token: &str, wd: &wifidirect::Creds) -> String {
    pair_link_with_bssid(hosts, port, fp, token, wd, None)
}

fn pair_link_with_bssid(hosts: &[String], port: u16, fp: &str, token: &str, wd: &wifidirect::Creds, bssid: Option<&str>) -> String {
    let mut link = format!("phonebridge://pair?h={}&p={port}&f={fp}&t={token}&w={}&k={}", hosts.join(","), wd.ssid, wd.pass);
    if let Some(b) = bssid {
        link.push_str("&b=");
        link.push_str(b);
    }
    link
}

pub const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

/// "Start when I sign in": the Run entry for the installed daemon.
pub fn autostart() -> bool {
    if packaged() {
        use windows::ApplicationModel::StartupTaskState as S;
        return startup_task().and_then(|t| t.State()).is_ok_and(|s| s == S::Enabled || s == S::EnabledByPolicy);
    }
    reg(&["query", RUN_KEY, "/v", "PhoneBridge"])
}

pub fn set_autostart(on: bool, exe: &Path) -> bool {
    if packaged() {
        // Off in Task Manager › Startup apps can only be turned back on there: then this says false.
        let t = startup_task();
        return if on { t.and_then(|t| t.RequestEnableAsync()?.join()).is_ok_and(|s| s == windows::ApplicationModel::StartupTaskState::Enabled) } else { t.and_then(|t| t.Disable()).is_ok() };
    }
    if on {
        reg(&["add", RUN_KEY, "/v", "PhoneBridge", "/t", "REG_SZ", "/f", "/d", &format!("\"{}\"", exe.display())])
    } else {
        reg(&["delete", RUN_KEY, "/v", "PhoneBridge", "/f"])
    }
}

/// Checks whether the Wi-Fi Direct firewall Allow rule is present and no daemon Block rule exists.
pub fn firewall_wifi_direct_ok() -> bool {
    use std::os::windows::process::CommandExt;
    const NAME: &str = "Phone Bridge Link (Wi-Fi Direct)";
    const LEGACY_NAME: &str = "Phone Bridge (Wi-Fi Direct)";
    let has = std::process::Command::new("netsh").args(["advfirewall", "firewall", "show", "rule"]).arg(format!("name={NAME}")).creation_flags(0x0800_0000).output();
    let has_legacy = std::process::Command::new("netsh").args(["advfirewall", "firewall", "show", "rule"]).arg(format!("name={LEGACY_NAME}")).creation_flags(0x0800_0000).output();
    let has_allow = has.is_ok_and(|o| o.status.success()) || has_legacy.is_ok_and(|o| o.status.success());
    let has_block = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "if (Get-NetFirewallApplicationFilter | Where-Object { $_.Program -like '*phone-bridge-daemon.exe' } | Get-NetFirewallRule | Where-Object { $_.Action -eq 'Block' -and $_.Direction -eq 'Inbound' -and $_.Enabled -eq 'True' }) { exit 0 } else { exit 1 }"])
        .creation_flags(0x0800_0000)
        .status()
        .is_ok_and(|s| s.success());
    has_allow && !has_block
}

static FW_CACHE: std::sync::Mutex<Option<bool>> = std::sync::Mutex::new(None);

pub fn cached_firewall_ok() -> Option<bool> {
    *FW_CACHE.lock().unwrap()
}

pub fn refresh_firewall_cache() -> bool {
    let ok = firewall_wifi_direct_ok();
    *FW_CACHE.lock().unwrap() = Some(ok);
    ok
}

/// Windows classes the Wi-Fi Direct group as an unidentified (Public) network, where the Private-only
/// rule does not apply—and choosing "Private only" at Windows' first prompt leaves an explicit
/// Public Block rule on `phone-bridge-daemon.exe` that overrides Allow rules. This opens only the
/// Phone Bridge Link port on 192.168.137.0/24 and clears any Public Inbound Block rule for the daemon
/// (Windows Firewall's default inbound block still keeps all other public networks closed).
pub fn firewall_wifi_direct() -> bool {
    use std::os::windows::process::CommandExt;
    const NAME: &str = "Phone Bridge Link (Wi-Fi Direct)";
    if firewall_wifi_direct_ok() {
        *FW_CACHE.lock().unwrap() = Some(true);
        return true;
    }
    let Ok(port) = Config::load().map(|c| c.port) else { return false };
    let script = format!(
        "netsh advfirewall firewall show rule name=\"{NAME}\" >$null 2>$null; if ($LASTEXITCODE -ne 0) {{ netsh advfirewall firewall add rule name=\"{NAME}\" dir=in action=allow protocol=TCP localport={port} localip=192.168.137.0/24 remoteip=192.168.137.0/24 profile=any | Out-Null }}; Get-NetFirewallApplicationFilter | Where-Object {{ $_.Program -like '*phone-bridge-daemon.exe' }} | Get-NetFirewallRule | Where-Object {{ $_.Action -eq 'Block' -and $_.Direction -eq 'Inbound' }} | Remove-NetFirewallRule"
    );
    let encoded = base64::engine::general_purpose::STANDARD.encode(script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    let ok = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command"])
        .arg(format!("$p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList '-NoProfile','-EncodedCommand','{encoded}'; exit $p.ExitCode"))
        .creation_flags(0x0800_0000)
        .status()
        .is_ok_and(|s| s.success());
    let verified = if ok { firewall_wifi_direct_ok() } else { false };
    *FW_CACHE.lock().unwrap() = Some(verified);
    verified
}

fn reg(args: &[&str]) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg").args(args).creation_flags(0x0800_0000).output().is_ok_and(|o| o.status.success())
}

/// The Phone Bridge Link window (Start menu, tray), on the loopback viewer port behind its secret.
/// `page` picks a section: "" (home) or e.g. "#pair".
pub fn open_panel(page: &str) -> Result<(), String> {
    let base = fs::read_to_string(state_dir().join("local.url")).map_err(|_| "Phone Bridge Link is not running".to_string())?;
    if !base.starts_with("http://127.0.0.1:") {
        return Err("local.url looks wrong; restart Phone Bridge Link".into());
    }
    window::open(format!("{base}app{page}"));
    Ok(())
}

// ---------- config ----------

#[derive(Serialize, Deserialize)]
pub struct Config {
    pub port: u16,
    /// Only files under these folders are visible to the phone.
    pub roots: Vec<PathBuf>,
    /// Subset of `roots` where the phone can view/download but cannot delete.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub read_only: Vec<PathBuf>,
}

impl Config {
    pub fn save(&self) -> std::io::Result<()> {
        fs::write(state_dir().join("config.json"), serde_json::to_string_pretty(self).unwrap())
    }

    pub fn is_read_only(&self, p: &Path) -> bool {
        is_read_only_in(p, &self.read_only)
    }

    /// Creates config.json with defaults on first run; never overwrites a file the user edited.
    pub fn load() -> Result<Config, String> {
        let p = state_dir().join("config.json");
        type Stamp = (Option<SystemTime>, u64);
        static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(Stamp, Config)>>> = std::sync::OnceLock::new();
        let meta = fs::metadata(&p).ok();
        let stamp: Stamp = meta.as_ref().map(|m| (m.modified().ok(), m.len())).unwrap_or((None, 0));
        if meta.is_some() {
            if let Some((s, c)) = CACHE.get_or_init(Default::default).lock().unwrap().as_ref() {
                if *s == stamp {
                    return Ok(Config { port: c.port, roots: c.roots.clone(), read_only: c.read_only.clone() });
                }
            }
        }
        let cfg = match fs::read_to_string(&p) {
            // Strip a BOM: Windows PowerShell 5 and some editors add one.
            Ok(s) => serde_json::from_str::<Config>(s.trim_start_matches('\u{feff}')).map_err(|e| format!("bad {}: {e}", p.display()))?,
            Err(_) => {
                // Personal folders only, not the whole profile: AppData/.ssh hold secrets.
                let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
                let roots = ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music"]
                    .iter()
                    .map(|n| home.join(n))
                    .filter(|p| p.is_dir())
                    .collect();
                let c = Config { port: 47321, roots, read_only: Vec::new() };
                fs::write(&p, serde_json::to_string_pretty(&c).unwrap()).map_err(|e| e.to_string())?;
                c
            }
        };
        let meta2 = fs::metadata(&p).ok();
        let stamp2: Stamp = meta2.as_ref().map(|m| (m.modified().ok(), m.len())).unwrap_or((None, 0));
        *CACHE.get_or_init(Default::default).lock().unwrap() = Some((stamp2, Config { port: cfg.port, roots: cfg.roots.clone(), read_only: cfg.read_only.clone() }));
        Ok(cfg)
    }
}

fn is_read_only_in(p: &Path, read_only: &[PathBuf]) -> bool {
    if read_only.is_empty() {
        return false;
    }
    let Ok(c) = fs::canonicalize(p) else { return false };
    read_only.iter().filter_map(|r| fs::canonicalize(r).ok()).any(|r| c.starts_with(&r))
}

// ---------- identity & tokens ----------

pub struct Identity {
    pub cert: Vec<u8>,
    pub key: Vec<u8>,
}

/// The private key is stored DPAPI-encrypted (`key.dpapi`): only this Windows user on this
/// machine can decrypt it, so a copied or backed-up state folder can't impersonate the laptop.
pub fn identity() -> Result<Identity, String> {
    let d = state_dir();
    if let Ok(cert) = fs::read(d.join("cert.der")) {
        if let Ok(sealed) = fs::read(d.join("key.dpapi")) {
            return Ok(Identity { cert, key: dpapi(&sealed, false)? });
        }
        if let Ok(key) = fs::read(d.join("key.der")) {
            seal_key(&d, &key)?; // migrate an older plain key file
            return Ok(Identity { cert, key });
        }
    }
    let ck = rcgen::generate_simple_self_signed(vec!["phone-bridge".into()]).map_err(|e| e.to_string())?;
    let id = Identity { cert: ck.cert.der().to_vec(), key: ck.key_pair.serialize_der() };
    fs::write(d.join("key.dpapi"), dpapi(&id.key, true)?).map_err(|e| e.to_string())?; // sealed, never plain on disk
    fs::write(d.join("cert.der"), &id.cert).map_err(|e| e.to_string())?;
    Ok(id)
}

/// Writes key.dpapi, proves it decrypts back to the same key, and only then deletes key.der.
fn seal_key(d: &Path, key: &[u8]) -> Result<(), String> {
    let sealed = dpapi(key, true)?;
    fs::write(d.join("key.dpapi"), &sealed).map_err(|e| e.to_string())?;
    if dpapi(&sealed, false)? != key {
        return Err("DPAPI round-trip mismatch; kept key.der".into());
    }
    let _ = fs::remove_file(d.join("key.der"));
    Ok(())
}

pub(crate) fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB},
    };
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: input points at `data` for the call; out is allocated by Windows and freed below.
    let ok = unsafe {
        if protect {
            CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 {
        return Err(format!("DPAPI: {}", std::io::Error::last_os_error()));
    }
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe { LocalFree(out.pbData as _) };
    Ok(v)
}

pub fn fingerprint(cert: &[u8]) -> String {
    B64.encode(Sha256::digest(cert))
}

pub fn random_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    B64.encode(b)
}

pub fn hash(token: &str) -> String {
    B64.encode(Sha256::digest(token.as_bytes()))
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Device {
    pub name: String,
    pub token_hash: String,
    pub paired_at: u64,
    /// Gets "Send to my phone" files (set with `phone-bridge send-to`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub send_to: bool,
    /// Optional custom label chosen on the PC or phone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nickname: Option<String>,
}

impl Device {
    pub fn display_name(&self) -> &str {
        self.nickname.as_deref().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(&self.name)
    }
}

/// Token hash of the phone that gets "Send to my phone" files: the one picked with `send-to`,
/// else the first paired, so a later test device never takes them by accident.
pub fn send_target() -> Option<String> {
    pick_target(&load_devices())
}

fn pick_target(d: &[Device]) -> Option<String> {
    d.iter().find(|x| x.send_to).or_else(|| d.iter().min_by_key(|x| x.paired_at)).map(|x| x.token_hash.clone())
}

pub fn device_display_name(token_hash: &str) -> String {
    load_devices()
        .into_iter()
        .find(|d| d.token_hash == token_hash)
        .map(|d| d.display_name().to_string())
        .unwrap_or_else(|| "Phone".into())
}

#[cfg(test)]
#[test]
fn send_target_is_the_picked_phone_else_the_first_paired() {
    let dev = |n: &str, at, send_to| Device { name: n.into(), token_hash: n.into(), paired_at: at, send_to, nickname: None };
    assert_eq!(pick_target(&[]), None);
    assert_eq!(pick_target(&[dev("test", 9, false), dev("phone", 5, false)]).as_deref(), Some("phone"));
    assert_eq!(pick_target(&[dev("test", 9, true), dev("phone", 5, false)]).as_deref(), Some("test"));
}

/// Live phone telemetry reported over TLS (`POST /status`). Kept in RAM only, never written to disk.
#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct PhoneStatus {
    #[serde(default)]
    pub friendly_name: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub battery: Option<u8>,
    #[serde(default)]
    pub charging: bool,
    #[serde(default)]
    pub plugged: String,
    #[serde(default)]
    pub wifi: bool,
    #[serde(default)]
    pub cellular: bool,
    #[serde(default)]
    pub ringer: String,
    #[serde(default)]
    pub dnd: bool,
    #[serde(default)]
    pub power_saver: bool,
    #[serde(default)]
    pub airplane: bool,
    #[serde(default)]
    pub app_version_code: Option<u32>,
    #[serde(default)]
    pub app_version_name: String,
    #[serde(default)]
    pub updated_at: u64,
}

fn status_map() -> &'static std::sync::Mutex<std::collections::HashMap<String, PhoneStatus>> {
    static MAP: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, PhoneStatus>>> = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub fn phone_status(token_hash: &str) -> Option<PhoneStatus> {
    status_map().lock().unwrap().get(token_hash).cloned()
}

pub fn clean_label(s: &str, max_chars: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max_chars).collect::<String>().trim().to_string()
}

async fn status_update(axum::Extension(who): axum::Extension<Caller>, Json(mut s): Json<PhoneStatus>) -> StatusCode {
    s.friendly_name = clean_label(&s.friendly_name, 64);
    s.model = clean_label(&s.model, 64);
    s.plugged = clean_label(&s.plugged, 16);
    s.ringer = clean_label(&s.ringer, 16);
    s.app_version_name = clean_label(&s.app_version_name, 24);
    s.battery = s.battery.map(|b| b.min(100));
    s.updated_at = now();
    let display = device_display_name(&who.0);
    if !display.is_empty() && display != "Phone" {
        explorer::update_label(&display);
    } else if !s.friendly_name.is_empty() {
        explorer::update_label(&s.friendly_name);
    }
    status_map().lock().unwrap().insert(who.0, s);
    StatusCode::NO_CONTENT
}

/// Which paired phone made the request (its token hash), set by `auth`.
#[derive(Clone)]
pub struct Caller(pub String);

pub fn load_devices() -> Vec<Device> {
    let p = state_dir().join("devices.json");
    type Stamp = (Option<SystemTime>, u64);
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(Stamp, Vec<Device>)>>> = std::sync::OnceLock::new();
    let meta = fs::metadata(&p).ok();
    let Some(m) = meta else {
        return Vec::new();
    };
    let stamp: Stamp = (m.modified().ok(), m.len());
    let cache = CACHE.get_or_init(Default::default);
    if let Some((s, list)) = cache.lock().unwrap().as_ref() {
        if *s == stamp {
            return list.clone();
        }
    }
    let list: Vec<Device> = fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    *cache.lock().unwrap() = Some((stamp, list.clone()));
    list
}

pub fn save_devices(d: &[Device]) -> std::io::Result<()> {
    fs::write(state_dir().join("devices.json"), serde_json::to_string_pretty(d).unwrap())
}

#[derive(Serialize, Deserialize)]
pub struct Pending {
    pub token_hash: String,
    pub expires: u64,
}

// ---------- server ----------

pub async fn serve() -> Result<(), String> {
    // ring instead of aws-lc-rs: builds without cmake/nasm. LAN-only TLS, so no post-quantum KEX yet.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let cfg = Config::load()?;
    let id = identity()?;
    // TLS 1.3 only: forward secrecy and AEAD ciphers always, no downgrade to older versions.
    let mut sc = rustls::ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
        .with_no_client_auth()
        .with_single_cert(
            vec![id.cert.clone().into()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(id.key.clone()).into(),
        )
        .map_err(|e| e.to_string())?;
    sc.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let tls = axum_server::tls_rustls::RustlsConfig::from_config(std::sync::Arc::new(sc));

    // Instance name is a fingerprint prefix so the phone can find *its* laptop without us
    // broadcasting the computer's name on the network.
    let instance = format!("pb-{}", &fingerprint(&id.cert)[..8]);
    let mdns = mdns_sd::ServiceDaemon::new().map_err(|e| e.to_string())?;
    let info = mdns_sd::ServiceInfo::new(
        SERVICE_TYPE,
        &instance,
        &format!("{instance}.local."),
        "",
        cfg.port,
        None::<std::collections::HashMap<String, String>>,
    )
    .map_err(|e| e.to_string())?
    .enable_addr_auto();
    mdns.register(info).map_err(|e| e.to_string())?;
    let port = cfg.port;
    std::thread::spawn(move || usb::watch(port));
    std::thread::spawn(wifidirect::watch);
    std::thread::spawn(tray::run);
    std::thread::spawn(tailscale::watch);
    std::thread::spawn(|| { refresh_firewall_cache(); });
    pfs::clear_preview_cache();
    explorer::start(tokio::runtime::Handle::current());

    let app = Router::new()
        .route("/ping", get(|| async { StatusCode::NO_CONTENT }))
        .route("/roots", get(roots))
        // The phone learns new addresses here (e.g. Tailscale installed after pairing) so it can reach us from anywhere.
        .route("/addrs", get(|| async { local_ipv4s().map(Json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR) }))
        .route("/wifidirect", get(wd_creds))
        .route("/wifidirect/start", post(wd_start))
        .route("/wifidirect/stop", post(wd_stop))
        .route("/status", post(status_update))
        .route("/list", get(list))
        .route("/file", get(file))
        .route("/thumb", get(thumb))
        .route("/screen", post(screen::upload))
        .route("/screen264", post(screen::upload264))
        .route("/cam", post(cam::upload))
        .route("/mic", post(mic::upload))
        .route("/pfs/reply", post(pfs::reply))
        .route("/pfs/error", post(pfs::error))
        .route("/pfs/file", post(pfs::file_reply))
        .route("/pfs/raw", post(pfs::raw_reply))
        .route("/pfs/thumb", post(pfs::thumb_reply))
        .route("/pfs/upload", get(pfs::upload_source))
        .route("/events", get(outbox::events))
        .route("/outbox", get(outbox::take))
        .route("/outbox/done", post(outbox::done))
        .route("/clipboard", get(desk::clip_get).post(desk::clip_set))
        .route("/info", get(desk::info))
        .route("/delete", post(delete))
        .route("/upload", post(upload))
        .route_layer(middleware::from_fn(auth))
        .route("/pair", post(pair)); // added after route_layer, so it is the only unauthenticated route

    log(&format!("listening on port {}", cfg.port));
    tokio::spawn(async {
        if let Err(e) = screen::serve_viewer().await {
            log(&format!("screen viewer: {e}"));
        }
    });
    axum_server::bind_rustls(([0, 0, 0, 0], cfg.port).into(), tls)
        .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>()) // peer address → link kind in the tray
        .await
        .map_err(|e| e.to_string())
}

fn eq_ct(a: &str, b: &str) -> bool {
    let (ab, bb) = (a.as_bytes(), b.as_bytes());
    let mut diff = (ab.len() ^ bb.len()) as u8;
    for i in 0..ab.len().min(bb.len()) {
        diff |= ab[i] ^ bb[i];
    }
    diff == 0
}

async fn auth(mut req: Request, next: Next) -> Result<Response, StatusCode> {
    if *paused().borrow() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let tok = req
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let h = hash(tok);
    // Read on every request so `phone-bridge revoke` takes effect without a restart.
    if let Some(dev) = load_devices().into_iter().find(|d| eq_ct(&d.token_hash, &h)) {
        if let Some(peer) = req.extensions().get::<axum::extract::ConnectInfo<std::net::SocketAddr>>() {
            tray::touch(&h, dev.display_name(), peer.0.ip());
        }
        req.extensions_mut().insert(Caller(h));
        Ok(next.run(req).await)
    } else {
        log("rejected a request with an unknown device token");
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn wd_creds() -> Result<Json<serde_json::Value>, StatusCode> {
    let c = wifidirect::creds().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(serde_json::json!({ "ssid": c.ssid, "pass": c.pass, "bssid": wifidirect::bssid() })))
}

async fn wd_start() -> Response {
    match tokio::task::spawn_blocking(wifidirect::request_on).await {
        Ok(Ok((c, bssid))) => Json(serde_json::json!({ "ssid": c.ssid, "pass": c.pass, "bssid": bssid })).into_response(),
        Ok(Err(e)) => (StatusCode::SERVICE_UNAVAILABLE, e).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn wd_stop() -> StatusCode {
    wifidirect::request_off();
    StatusCode::NO_CONTENT
}

#[derive(Deserialize)]
struct PairReq {
    token: String,
    name: String,
}

async fn pair(Json(r): Json<PairReq>) -> Result<Json<serde_json::Value>, StatusCode> {
    if *paused().borrow() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    // Claim the one-time code first: of two attempts at once only one rename succeeds.
    let p = state_dir().join(format!("pending-{}.json", &random_token()[..10]));
    fs::rename(state_dir().join("pending.json"), &p).map_err(|_| StatusCode::FORBIDDEN)?;
    let pending: Result<Pending, _> = fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .ok_or(StatusCode::FORBIDDEN);
    let _ = fs::remove_file(&p); // used up either way
    let pending = pending?;
    if pending.expires < now() || !eq_ct(&pending.token_hash, &hash(&r.token)) {
        // Any wrong or late attempt burns the code: pair again.
        log("pairing attempt rejected; code discarded");
        notify("Pairing attempt rejected", "A device sent a wrong or expired pairing code. Nothing was shared.");
        return Err(StatusCode::FORBIDDEN);
    }
    let token = random_token();
    let mut devs = load_devices();
    let name: String = clean_label(&r.name, 64);
    let name = if name.is_empty() { "Phone".into() } else { name };
    // shortcut: a phone pairing again is matched by name and replaces its old entry (keeping its place
    // as the "Send to my phone" target); two phones of the same model would need `revoke` to tell apart.
    match devs.iter_mut().find(|d| d.name == name) {
        Some(d) => d.token_hash = hash(&token),
        None => devs.push(Device { name: name.clone(), token_hash: hash(&token), paired_at: now(), send_to: false, nickname: None }),
    }
    save_devices(&devs).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    log(&format!("paired {}", name.replace(char::is_control, " ")));
    notify("New phone paired", &format!("{name} can now browse your shared folders. Remove it in the Phone Bridge Link window."));
    Ok(Json(serde_json::json!({ "token": token })))
}

#[derive(Serialize)]
struct Entry {
    name: String,
    path: String,
    dir: bool,
    size: u64,
    modified: u64,
    #[serde(rename = "readOnly")]
    read_only: bool,
}

fn entry(path: &Path, read_only: bool) -> Option<Entry> {
    let m = fs::metadata(path).ok()?;
    Some(Entry {
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string()),
        path: path.to_string_lossy().into_owned(),
        dir: m.is_dir(),
        size: m.len(),
        modified: m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0),
        read_only,
    })
}

/// Canonicalizes (resolving `..`, symlinks and junctions) and refuses anything outside the roots.
fn resolve(p: &str) -> Result<PathBuf, StatusCode> {
    let cfg = Config::load().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    resolve_in(p, &cfg.roots)
}

fn resolve_in(p: &str, roots: &[PathBuf]) -> Result<PathBuf, StatusCode> {
    let c = fs::canonicalize(p).map_err(|_| StatusCode::NOT_FOUND)?;
    if roots.iter().filter_map(|r| fs::canonicalize(r).ok()).any(|r| c.starts_with(&r)) {
        Ok(c)
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

/// Like [resolve] but also refuses the shared roots themselves: renaming or deleting one would
/// break the config (and deleting "my folder" from a phone is never what anyone wants).
fn resolve_child(p: &str) -> Result<PathBuf, StatusCode> {
    let cfg = Config::load().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let c = resolve_in(p, &cfg.roots)?;
    if cfg.roots.iter().filter_map(|r| fs::canonicalize(r).ok()).any(|r| r == c) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(c)
}

/// A plain Windows file name: no path parts, no reserved characters, no DOS device names.
fn valid_name(n: &str) -> bool {
    if n.is_empty()
        || n.len() > 255
        || n == "."
        || n == ".."
        || n.ends_with(['.', ' '])
        || n.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
    {
        return false;
    }
    let stem = n.split('.').next().unwrap_or(n).to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    )
}

#[derive(Deserialize)]
struct DeleteReq {
    path: String,
}

async fn delete(Json(r): Json<DeleteReq>) -> Result<StatusCode, StatusCode> {
    let cfg = Config::load().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let p = resolve_child(&r.path)?;
    if cfg.is_read_only(&p) {
        return Err(StatusCode::FORBIDDEN);
    }
    tokio::task::spawn_blocking(move || trash::delete(&p))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(|_| StatusCode::FORBIDDEN)?;
    log("moved an item to the Recycle Bin");
    Ok(StatusCode::OK)
}

/// Small upright JPEG preview for the phone's gallery grid.
async fn thumb(Query(q): Query<PathQ>) -> Result<Response, StatusCode> {
    use image::ImageDecoder;
    let p = resolve(&q.path)?;
    // A gallery asks for dozens at once: decode a few at a time, the rest wait their turn.
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _slot = SLOTS.acquire().await.map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let jpg = tokio::task::spawn_blocking(move || -> image::ImageResult<Vec<u8>> {
        let decoded = (|| {
            let mut dec = image::ImageReader::open(&p)?.with_guessed_format()?.into_decoder()?;
            let orientation = dec.orientation()?;
            let mut img = image::DynamicImage::from_decoder(dec)?;
            img.apply_orientation(orientation);
            image::ImageResult::Ok(img)
        })();
        // Videos, HEIC and the like: ask Windows' thumbnail engine instead.
        let img = match decoded {
            Ok(i) => i,
            Err(e) => match shellthumb::rgb(&p, 320) {
                Some((w, h, px)) => image::DynamicImage::ImageRgb8(image::RgbImage::from_raw(w, h, px).ok_or(e)?),
                None => {
                    log(&format!("no thumbnail: {e}")); // never the file name
                    return Err(e);
                }
            },
        };
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img.thumbnail(320, 320).to_rgb8()).write_to(&mut out, image::ImageFormat::Jpeg)?;
        Ok(out.into_inner())
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::UNSUPPORTED_MEDIA_TYPE)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "image/jpeg")], jpg).into_response())
}

/// Where files sent from the phone land.
fn inbox() -> PathBuf {
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Downloads").join("Phone Bridge")
}

/// `name`, or `name (1).ext`, `name (2).ext`… whichever is free. Never overwrites.
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    (1..).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|c| !c.exists()).unwrap()
}

#[derive(Deserialize)]
struct UploadQ {
    name: String,
}

/// "Send to laptop": the body is the raw file. Written to a temp file first, so a dropped
/// connection never leaves a half file under the real name.
async fn upload(axum::Extension(who): axum::Extension<Caller>, headers: axum::http::HeaderMap, Query(q): Query<UploadQ>, body: Body) -> Result<Json<serde_json::Value>, StatusCode> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    if !valid_name(&q.name) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let total = headers
        .get(axum::http::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let phone = device_display_name(&who.0);
    let tid = transfers::start("down", &q.name, total, &phone, "active");
    let dir = inbox();
    if fs::create_dir_all(&dir).is_err() {
        transfers::finish(tid, 0, false);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    let part = dir.join(format!(".incoming-{}.part", &random_token()[..10]));
    let mut f = match tokio::fs::File::create(&part).await {
        Ok(f) => f,
        Err(_) => {
            transfers::finish(tid, 0, false);
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let mut s = body.into_data_stream();
    let mut ok = true;
    let mut written: u64 = 0;
    let mut last_tick = std::time::Instant::now();
    while let Some(chunk) = s.next().await {
        match chunk {
            Ok(b) if f.write_all(&b).await.is_ok() => {
                written += b.len() as u64;
                if last_tick.elapsed() >= std::time::Duration::from_millis(80) {
                    transfers::progress(tid, written, total);
                    last_tick = std::time::Instant::now();
                }
            }
            _ => {
                ok = false;
                break;
            }
        }
    }
    transfers::progress(tid, written, total);
    ok &= f.flush().await.is_ok();
    drop(f);
    if !ok {
        let _ = fs::remove_file(&part);
        transfers::finish(tid, written, false);
        return Err(StatusCode::BAD_REQUEST);
    }
    let target = free_name(&dir, &q.name);
    if fs::rename(&part, &target).is_err() {
        let _ = fs::remove_file(&part);
        transfers::finish(tid, written, false);
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }
    transfers::finish(tid, written, true);
    transfers::set_path(tid, target.clone());
    log("received a file from the phone");
    notify("File received from phone", &format!("Saved to Downloads\\Phone Bridge as {}", target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    Ok(Json(serde_json::json!({ "saved": target.file_name().map(|n| n.to_string_lossy().into_owned()) })))
}

async fn roots() -> Result<Json<Vec<Entry>>, StatusCode> {
    let cfg = Config::load().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(
        cfg.roots
            .iter()
            .filter_map(|r| fs::canonicalize(r).ok())
            .filter_map(|r| entry(&r, cfg.is_read_only(&r)))
            .collect(),
    ))
}

#[derive(Deserialize)]
struct PathQ {
    path: String,
}

async fn list(Query(q): Query<PathQ>) -> Result<Json<Vec<Entry>>, StatusCode> {
    let cfg = Config::load().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let dir = resolve_in(&q.path, &cfg.roots)?;
    let ro = cfg.is_read_only(&dir);
    let mut v: Vec<Entry> = tokio::task::spawn_blocking(move || {
        fs::read_dir(&dir).map(|rd| rd.flatten().filter_map(|e| entry(&e.path(), ro)).collect())
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::FORBIDDEN)?;
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(Json(v))
}

async fn file(Query(q): Query<PathQ>, req: Request) -> Result<Response, StatusCode> {
    let p = resolve(&q.path)?;
    if !p.is_file() {
        return Err(StatusCode::NOT_FOUND);
    }
    // ServeFile handles Range requests and content types.
    let res = tower_http::services::ServeFile::new(p).oneshot(req).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(res.map(Body::new).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_thumbnail() {
        let f = std::env::temp_dir().join(format!("pb-thumb-{}.png", random_token()));
        image::RgbImage::from_pixel(64, 48, image::Rgb([200, 30, 30])).save(&f).unwrap();
        let (w, h, px) = shellthumb::rgb(&f, 320).expect("Windows gives a thumbnail for a PNG");
        let _ = fs::remove_file(&f);
        assert!(w > 0 && h > 0 && px.len() == (w * h * 3) as usize);
    }

    #[test]
    #[ignore] // needs a video: PB_VIDEO=<path> cargo test -- --ignored
    fn windows_video_thumbnail() {
        let p = std::env::var("PB_VIDEO").unwrap();
        assert!(shellthumb::rgb(Path::new(&p), 320).is_some());
        assert!(shellthumb::rgb(&fs::canonicalize(&p).unwrap(), 320).is_some(), r"\\?\ form works too");
    }

    #[test]
    fn resolve_stays_inside_roots() {
        let base = std::env::temp_dir().join(format!("pb-test-{}", random_token()));
        let root = base.join("shared");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::create_dir_all(base.join("shared2")).unwrap();
        fs::write(base.join("secret.txt"), "x").unwrap();
        let roots = vec![root.clone()];
        let s = |p: PathBuf| p.to_string_lossy().into_owned();

        assert!(resolve_in(&s(root.join("sub")), &roots).is_ok());
        assert_eq!(resolve_in(&s(root.join("..").join("secret.txt")), &roots), Err(StatusCode::FORBIDDEN));
        assert_eq!(resolve_in(&s(base.join("shared2")), &roots), Err(StatusCode::FORBIDDEN)); // prefix trick
        assert_eq!(resolve_in(&s(root.join("missing")), &roots), Err(StatusCode::NOT_FOUND));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn dpapi_round_trip() {
        let sealed = dpapi(b"secret key bytes", true).unwrap();
        assert_ne!(sealed, b"secret key bytes");
        assert_eq!(dpapi(&sealed, false).unwrap(), b"secret key bytes");
    }

    #[test]
    fn free_names() {
        let d = std::env::temp_dir().join(format!("pb-free-{}", &random_token()[..8]));
        fs::create_dir_all(&d).unwrap();
        assert_eq!(free_name(&d, "a.jpg"), d.join("a.jpg"));
        fs::write(d.join("a.jpg"), "x").unwrap();
        fs::write(d.join("a (1).jpg"), "x").unwrap();
        assert_eq!(free_name(&d, "a.jpg"), d.join("a (2).jpg"));
        fs::write(d.join("noext"), "x").unwrap();
        assert_eq!(free_name(&d, "noext"), d.join("noext (1)"));
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn names() {
        assert!(valid_name("report v2.pdf"));
        for bad in ["", ".", "..", "a/b", r"a\b", "x:y", "trailing.", "trailing ", "q?"] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn ipv4_filtering_and_ranking() {
        let lan: std::net::Ipv4Addr = "192.168.0.100".parse().unwrap();
        let priv10: std::net::Ipv4Addr = "10.0.0.5".parse().unwrap();
        let vpn172: std::net::Ipv4Addr = "172.18.96.1".parse().unwrap();
        let ts: std::net::Ipv4Addr = "100.64.1.2".parse().unwrap();
        assert_eq!(ipv4_rank(lan), 0);
        assert_eq!(ipv4_rank(priv10), 0);
        assert_eq!(ipv4_rank(vpn172), 1);
        assert_eq!(ipv4_rank(ts), 2);
        let listed = local_ipv4s().unwrap();
        assert!(listed.iter().all(|ip| !ip.starts_with("169.254.")));
        assert!(eq_ct("abc123", "abc123"));
        assert!(!eq_ct("abc123", "abc124"));
        assert!(!eq_ct("abc123", "abc12"));
    }

    #[test]
    fn read_only_roots_and_nickname_fallback() {
        let base = std::env::temp_dir().join(format!("pb-ro-{}", random_token()));
        let ro = base.join("archive");
        let rw = base.join("shared");
        fs::create_dir_all(ro.join("sub")).unwrap();
        fs::create_dir_all(&rw).unwrap();
        assert!(is_read_only_in(&ro.join("sub"), &[ro.clone()]));
        assert!(!is_read_only_in(&rw, &[ro.clone()]));
        let _ = fs::remove_dir_all(base);

        let mut d = Device { name: "CPH2797".into(), token_hash: "h".into(), paired_at: 1, send_to: false, nickname: None };
        assert_eq!(d.display_name(), "CPH2797");
        d.nickname = Some("   ".into());
        assert_eq!(d.display_name(), "CPH2797");
        d.nickname = Some("Work Phone".into());
        assert_eq!(d.display_name(), "Work Phone");
    }
}
