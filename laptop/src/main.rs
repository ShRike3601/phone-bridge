//! `phone-bridge` command-line tool. The server itself is `phone-bridge-daemon.exe` (no window).

use std::{fs, net::TcpStream, process::Command};

use phone_bridge::*;

/// Right-click entry on every file and folder (Windows 11: under "Show more options").
const MENU_KEY: &str = r"HKCU\Software\Classes\AllFilesystemObjects\shell\PhoneBridgeSend";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("pair") => pair(),
        Some("install") => install(),
        Some("uninstall") => uninstall(),
        Some("devices") => devices(),
        Some("send-to") => send_to(&args[1..].join(" ")),
        Some("view") => open_viewer(),
        Some("ring") => ring_phone().map(|_| println!("Ringing your phone. Stop it on the phone.")),
        Some("wifi-direct") => wifi_direct(),
        Some("tray-preview") => Ok(tray::run()), // hidden: the tray alone, no server (testing)
        Some("revoke") if args.len() == 2 => revoke(&args[1]),
        Some("rotate-key") if args.get(1).map(String::as_str) == Some("--yes") => rotate_key(),
        Some("rotate-key") => Err("rotate-key makes a new laptop key and unpairs EVERY phone. Run: phone-bridge rotate-key --yes".into()),
        _ => Err("usage: phone-bridge pair | install | uninstall | devices | send-to <name> | view | ring | wifi-direct | revoke <name> | rotate-key --yes".into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn daemon_exe() -> Result<std::path::PathBuf, String> {
    let p = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("phone-bridge-daemon.exe");
    p.is_file().then_some(p).ok_or("phone-bridge-daemon.exe not found next to this program".into())
}

fn pair() -> Result<(), String> {
    if TcpStream::connect(("127.0.0.1", Config::load()?.port)).is_err() {
        eprintln!("warning: daemon is not running; start it with `phone-bridge install`");
    }
    let (link, svg) = new_pairing()?;
    let file = state_dir().join("pair.svg");
    fs::write(&file, svg).map_err(|e| e.to_string())?;
    let _ = Command::new("cmd").args(["/C", "start", ""]).arg(&file).status();
    println!("Scan the QR with the Phone Bridge Link app (valid {} minutes, one use).", PAIR_SECONDS / 60);
    println!("QR file: {}", file.display());
    println!("Or open this link on the phone: {link}");
    Ok(())
}

/// Copies both programs to %LOCALAPPDATA%\phone-bridge\bin, so rebuilding never fights the running
/// copy, then (re)starts the daemon. Running `install` again is how you update.
fn install() -> Result<(), String> {
    let src = daemon_exe()?;
    let bin = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA not set")?).join("phone-bridge").join("bin");
    fs::create_dir_all(&bin).map_err(|e| e.to_string())?;
    let exe = bin.join("phone-bridge-daemon.exe");
    let _ = Command::new("taskkill").args(["/IM", "phone-bridge-daemon.exe", "/F"]).output();
    std::thread::sleep(std::time::Duration::from_millis(500)); // let Windows release the file
    if src != exe {
        fs::copy(&src, &exe).map_err(|e| format!("copy daemon: {e}"))?;
        let cli = std::env::current_exe().map_err(|e| e.to_string())?;
        fs::copy(&cli, bin.join("phone-bridge.exe")).map_err(|e| format!("copy cli: {e}"))?;
    }
    if !set_autostart(true, &exe) {
        return Err("could not add the logon entry".into());
    }
    let icon = bin.join("icon.ico");
    fs::write(&icon, include_bytes!("../assets/icon.ico")).map_err(|e| e.to_string())?;
    let reg = |key: &str, name: Option<&str>, val: &str| {
        let mut c = Command::new("reg");
        c.args(["add", key, "/f", "/d", val]);
        match name { Some(n) => c.args(["/v", n]), None => c.arg("/ve") };
        c.output().is_ok_and(|o| o.status.success())
    };
    let menu = reg(MENU_KEY, None, "Send to my phone")
        && reg(MENU_KEY, Some("Icon"), &icon.display().to_string())
        && reg(MENU_KEY, Some("MultiSelectModel"), "Player") // more than 15 selected items still works
        && reg(&format!(r"{MENU_KEY}\command"), None, &format!("\"{}\" send \"%1\"", exe.display()));
    if !menu {
        eprintln!("warning: could not add \"Send to my phone\" to the right-click menu");
    }
    // Start menu "Phone Bridge Link": opens its window, starting it first if it was quit.
    let esc = |s: String| s.replace('\'', "''");
    let lnk = start_menu_link()?;
    let ps = format!("$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='open';$s.IconLocation='{}';$s.Description='Phone Bridge Link';$s.Save()",
        esc(lnk.display().to_string()), esc(exe.display().to_string()), esc(icon.display().to_string()));
    if !Command::new("powershell").args(["-NoProfile", "-Command", &ps]).output().is_ok_and(|o| o.status.success()) {
        eprintln!("warning: could not add Phone Bridge Link to the Start menu");
    }
    if !firewall_wifi_direct() {
        eprintln!("warning: no firewall rule for the Wi-Fi Direct link (admin prompt declined?); run install again to retry");
    }
    Command::new(&exe).spawn().map_err(|e| e.to_string())?;
    println!("Installed to {}: the daemon starts at logon and is running now.", bin.display());
    println!("If Windows Firewall asks, allow it on PRIVATE networks only.");
    Ok(())
}

fn start_menu_link() -> Result<std::path::PathBuf, String> {
    let appdata = std::env::var_os("APPDATA").ok_or("APPDATA not set")?;
    Ok(std::path::PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\Phone Bridge Link.lnk"))
}

fn uninstall() -> Result<(), String> {
    let _ = Command::new("reg").args(["delete", RUN_KEY, "/v", "PhoneBridge", "/f"]).status();
    let _ = Command::new("reg").args(["delete", MENU_KEY, "/f"]).status();
    let _ = start_menu_link().map(fs::remove_file);
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let _ = fs::remove_file(std::path::PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\Phone Bridge.lnk"));
    }
    let _ = Command::new("taskkill").args(["/IM", "phone-bridge-daemon.exe", "/F"]).status();
    println!("Removed from logon and stopped. Keys and paired devices stay in {}", state_dir().display());
    Ok(())
}

/// Quick check of the Wi-Fi Direct link: starts the group for 20 s (the daemon keeps its own one
/// running, so this may report "did not start" while the daemon holds it). Never prints the passphrase.
fn wifi_direct() -> Result<(), String> {
    let c = wifidirect::creds()?;
    println!("SSID: {}", c.ssid);
    let g = wifidirect::start(&c)?;
    println!("Group started.");
    std::thread::sleep(std::time::Duration::from_secs(5)); // the address appears a moment after the group
    match wifidirect::group_ipv4() {
        Some(ip) => println!("PC address on the group: {ip}"),
        None => println!("No group address yet (Windows may assign it when the first phone joins)."),
    }
    std::thread::sleep(std::time::Duration::from_secs(15));
    let up = g.status() == windows::Devices::WiFiDirect::WiFiDirectAdvertisementPublisherStatus::Started;
    println!("After 20 s the group is {}. Stopping.", if up { "still up" } else { "DOWN (aborted by Windows)" });
    Ok(())
}

fn devices() -> Result<(), String> {
    let d = load_devices();
    if d.is_empty() {
        println!("No paired devices.");
    }
    let target = phone_bridge::send_target();
    for x in d {
        let mark = if target.as_deref() == Some(&x.token_hash) { "  <- gets \"Send to my phone\"" } else { "" };
        let disp = x.display_name();
        if disp != x.name {
            println!("{disp} ({})  (paired {}){mark}", x.name, x.paired_at);
        } else {
            println!("{}  (paired {}){mark}", x.name, x.paired_at);
        }
    }
    Ok(())
}

/// Picks the phone that gets "Send to my phone" files.
fn send_to(name: &str) -> Result<(), String> {
    let mut d = load_devices();
    if !d.iter().any(|x| x.name == name) {
        return Err(format!("no device named {name:?}; see `phone-bridge devices`"));
    }
    d.iter_mut().for_each(|x| x.send_to = x.name == name);
    save_devices(&d).map_err(|e| e.to_string())?;
    println!("\"Send to my phone\" now goes to {name}.");
    Ok(())
}

fn revoke(name: &str) -> Result<(), String> {
    let mut d = load_devices();
    let before = d.len();
    d.retain(|x| x.name != name);
    if d.len() == before {
        return Err(format!("no device named {name:?}"));
    }
    save_devices(&d).map_err(|e| e.to_string())?;
    phone_bridge::wifidirect::forget();
    println!("Revoked {name}. That phone can no longer connect.");
    Ok(())
}

/// New certificate + key; all phones are unpaired because they pinned the old certificate.
fn rotate_key() -> Result<(), String> {
    let d = state_dir();
    let _ = Command::new("taskkill").args(["/IM", "phone-bridge-daemon.exe", "/F"]).output();
    for f in ["cert.der", "key.dpapi", "key.der", "devices.json", "pending.json", "wifidirect.dpapi"] {
        let _ = fs::remove_file(d.join(f));
    }
    let id = identity()?;
    if let Ok(exe) = daemon_exe() {
        Command::new(exe).spawn().map_err(|e| e.to_string())?;
    }
    println!("New PC key (fingerprint {}…). All phones are unpaired: run `phone-bridge pair`.", &fingerprint(&id.cert)[..8]);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn pair_link_carries_wifi_direct() {
        let wd = phone_bridge::wifidirect::Creds { ssid: "DIRECT-PB-AB12".into(), pass: "Abc123".into() };
        let l = phone_bridge::pair_link(&["192.168.0.5".into(), "100.64.1.2".into()], 47321, "FP", "TOK", &wd);
        assert_eq!(l, "phonebridge://pair?h=192.168.0.5,100.64.1.2&p=47321&f=FP&t=TOK&w=DIRECT-PB-AB12&k=Abc123");
    }
}
