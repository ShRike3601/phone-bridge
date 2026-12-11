// No console window: this runs at logon in the background. Errors go to %APPDATA%\phone-bridge\daemon.log.
#![windows_subsystem = "windows"]

#[tokio::main(flavor = "current_thread")]
async fn main() {
    // Explorer's "Send to my phone" runs this program with `send <path>`: hand it to the running daemon.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("send") {
        if let Err(e) = phone_bridge::send_from_explorer(&args[1..]) {
            phone_bridge::notify("Could not send to your phone", &e);
        }
        return;
    }
    // No console: a crash would vanish without a trace, so it goes to the log too.
    std::panic::set_hook(Box::new(|p| phone_bridge::log(&format!("crash: {p}"))));
    // `open` (Start menu shortcut) shows the window; plain start (sign-in) stays in the background.
    // The Store copy is started without arguments either way: Windows says which it was.
    let open = args.first().map(String::as_str) == Some("open") || (phone_bridge::packaged() && !phone_bridge::started_at_sign_in());
    if std::net::TcpStream::connect(("127.0.0.1", phone_bridge::VIEWER_PORT)).is_ok() {
        if open {
            let _ = phone_bridge::open_panel("");
        }
        return; // already running: no second copy
    }
    if open {
        tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await; // the window's server is up by then
            let _ = phone_bridge::open_panel("");
            // Store copy, first start: the one admin prompt `install` asks for (Wi-Fi Direct firewall rule).
            let asked = phone_bridge::state_dir().join("firewall-asked");
            if phone_bridge::packaged() && !asked.exists() {
                let _ = std::fs::write(&asked, "");
                phone_bridge::notify("One question from Windows", "Allow Phone Bridge Link on the Wi-Fi Direct link, so your phone can reach this PC directly.");
                tokio::task::spawn_blocking(phone_bridge::firewall_wifi_direct);
            }
        });
    }
    if let Err(e) = phone_bridge::serve().await {
        phone_bridge::log(&format!("fatal: {e}"));
        std::process::exit(1);
    }
}
