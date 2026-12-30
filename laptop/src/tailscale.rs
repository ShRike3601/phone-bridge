//! Tailscale only when it's needed. After a one-time setup (one Windows admin prompt), Tailscale no
//! longer starts with Windows and its tray app no longer starts at sign-in; Phone Bridge Link starts the
//! Tailscale service when the phone has left the home links (cable, Wi-Fi, Wi-Fi Direct) and stops it
//! when the phone is back, nobody used it for a while, or Phone Bridge Link is turned off or quit.
//! Without the setup, Phone Bridge Link leaves Tailscale alone.

use std::{
    os::windows::process::CommandExt,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};

const NO_WINDOW: u32 = 0x0800_0000;
/// How long Tailscale waits for the phone after it left home, or after it last used Tailscale.
const GRACE: Duration = Duration::from_secs(15 * 60);
/// A home link that drops and comes back within this time (cable replugged, Wi-Fi blip) is no trip.
const SETTLE: Duration = Duration::from_secs(20);

struct State {
    local: u32,    // open phone streams over cable / Wi-Fi / Wi-Fi Direct
    tunnel: u32,   // open phone streams over Tailscale
    since: Option<Instant>, // last time the phone left a link (or "Turn on now")
    running: bool, // what we last told Windows
}
static S: Mutex<State> = Mutex::new(State { local: 0, tunnel: 0, since: None, running: false });

fn flag() -> std::path::PathBuf {
    crate::state_dir().join("tailscale-on-demand")
}

/// Setup done: Phone Bridge decides when Tailscale runs.
pub fn managed() -> bool {
    flag().is_file()
}

fn exe(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into())).join("Tailscale").join(name)
}

pub fn installed() -> bool {
    exe("tailscaled.exe").is_file()
}

/// Is the Tailscale service running now (as Windows says)?
pub fn running() -> bool {
    Command::new("sc").args(["query", "Tailscale"]).creation_flags(NO_WINDOW).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("RUNNING"))
}

/// The phone opened (`up`) or closed its `/events` stream over a link of this kind (see `tray::link_kind`).
pub fn link(kind: &str, up: bool) {
    {
        let mut s = S.lock().unwrap();
        let n = if kind == "Tailscale" { &mut s.tunnel } else { &mut s.local };
        *n = if up { *n + 1 } else { n.saturating_sub(1) };
        if !up {
            s.since = Some(Instant::now());
        }
    }
    apply();
}

/// Window's "Turn on now": run Tailscale for the grace time even though the phone hasn't left.
pub fn turn_on_now() {
    S.lock().unwrap().since = Some(Instant::now() - SETTLE);
    apply();
}

fn want(s: &State, now: Instant) -> bool {
    if s.tunnel > 0 {
        return true; // the phone is using it
    }
    if s.local > 0 {
        return false; // the phone is home
    }
    s.since.is_some_and(|t| now >= t + SETTLE && now < t + GRACE)
}

/// Starts or stops the service to match; no-op unless set up. Called on every change and each minute.
pub fn apply() {
    if !managed() {
        return;
    }
    let on = !*crate::paused().borrow() && want(&S.lock().unwrap(), Instant::now());
    let mut s = S.lock().unwrap();
    if on == s.running {
        return;
    }
    s.running = on;
    drop(s);
    crate::log(if on { "tailscale: starting (phone away)" } else { "tailscale: stopping (not needed)" });
    let _ = Command::new("sc").args([if on { "start" } else { "stop" }, "Tailscale"]).creation_flags(NO_WINDOW).output();
    crate::tray::refresh();
}

/// Daemon start: Tailscale off unless needed, then a check each minute (the grace time runs out on its own).
pub fn watch() {
    if managed() {
        S.lock().unwrap().running = true; // unknown at start: force a stop
        apply();
    }
    loop {
        std::thread::sleep(Duration::from_secs(60));
        apply();
    }
}

/// Quit: never leave Tailscale running behind us.
pub fn stop_now() {
    if managed() && running() {
        let _ = Command::new("sc").args(["stop", "Tailscale"]).creation_flags(NO_WINDOW).output();
    }
}

/// One admin prompt: Tailscale starts only on demand, this user may start/stop its service, its tray
/// app no longer starts at sign-in (Windows' own "disabled" switch for startup items, undoable), and
/// it keeps working without that tray app (`--unattended`). `on = false` puts all of it back.
pub fn set_managed(on: bool) -> Result<(), String> {
    let sid = user_sid().ok_or("could not read your Windows user id")?;
    let esc = |s: String| s.replace('\'', "''");
    let ts = esc(exe("tailscale.exe").display().to_string());
    let ts_ipn = esc(exe("tailscale-ipn.exe").display().to_string());
    let script = if on {
        format!(
            "$ErrorActionPreference='Continue'; & '{ts}' set --unattended=true 2>$null; \
             sc.exe config Tailscale start= demand | Out-Null; \
             $sd = ((sc.exe sdshow Tailscale) -join '').Trim(); \
             if ($sd -notmatch '{sid}') {{ sc.exe sdset Tailscale ($sd -replace '^D:', 'D:(A;;RPWPLCLORC;;;{sid})') | Out-Null }}; \
             reg add 'HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder' /v Tailscale.lnk /t REG_BINARY /d 030000000000000000000000 /f | Out-Null; \
             Stop-Process -Name tailscale-ipn -Force -ErrorAction SilentlyContinue; sc.exe stop Tailscale | Out-Null; exit 0"
        )
    } else {
        format!(
            "sc.exe config Tailscale start= auto | Out-Null; sc.exe start Tailscale | Out-Null; \
             reg add 'HKLM\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder' /v Tailscale.lnk /t REG_BINARY /d 020000000000000000000000 /f | Out-Null; \
             Start-Process '{ts_ipn}'; exit 0"
        )
    };
    // Runs elevated after the user accepts Windows' prompt; the window stays hidden.
    let outer = format!(
        "$p = Start-Process powershell -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList '-NoProfile','-EncodedCommand','{}'; exit $p.ExitCode",
        encode(&script)
    );
    let ok = Command::new("powershell").args(["-NoProfile", "-Command", &outer]).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success());
    if !ok {
        return Err("Windows did not allow it (the admin prompt was declined?)".into());
    }
    if on {
        std::fs::write(flag(), "").map_err(|e| e.to_string())?;
        S.lock().unwrap().running = false;
        apply();
    } else {
        let _ = std::fs::remove_file(flag());
    }
    Ok(())
}

/// PowerShell's -EncodedCommand: base64 of UTF-16LE, so no quoting trouble.
fn encode(s: &str) -> String {
    use base64::Engine;
    let b: Vec<u8> = s.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(b)
}

fn user_sid() -> Option<String> {
    let o = Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).creation_flags(NO_WINDOW).output().ok()?;
    let line = String::from_utf8_lossy(&o.stdout).into_owned();
    let sid = line.trim().rsplit(',').next()?.trim_matches('"').to_string();
    (sid.starts_with("S-1-") && sid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(sid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_only_while_away() {
        let t0 = Instant::now();
        let st = |local, tunnel, since| State { local, tunnel, since, running: false };
        assert!(!want(&st(0, 0, None), t0)); // never connected: off
        assert!(!want(&st(1, 0, Some(t0)), t0 + SETTLE * 2)); // home: off
        assert!(!want(&st(0, 0, Some(t0)), t0 + SETTLE / 2)); // just dropped: wait a moment
        assert!(want(&st(0, 0, Some(t0)), t0 + SETTLE)); // left home: on
        assert!(!want(&st(0, 0, Some(t0)), t0 + GRACE)); // nobody came: off again
        assert!(want(&st(0, 1, Some(t0)), t0 + GRACE * 4)); // phone uses it: stays on
    }
}
