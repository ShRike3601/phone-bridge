# laptop: Rust daemon and CLI

- Reads: `../_shared/rules.md`, `../_shared/protocol.md`
- Code: `src/lib.rs` (config, identity, server, routes), `src/screen.rs` + `src/view264.html` (screen-share intake + local viewer),
  `src/desk.rs` (clipboard, laptop name), `src/notes.rs` (phone notifications as toasts with Reply/Dismiss, WinRT), `src/shellthumb.rs` (Windows thumbnails for video/HEIC), `src/usb.rs` (adb reverse USB link), `src/wifidirect.rs` (own Wi-Fi Direct network via WinRT, kept up by the daemon), `src/outbox.rs` (Send to my phone), `src/tray.rs` (tray icon + menu, own Win32 thread; also the folder picker), `src/tailscale.rs` (Tailscale service only while the phone is away; one-time admin setup from the window), `src/panel.rs` + `src/panel.html` (the Phone Bridge window: status, phones, shared folders, settings; loopback behind the secret, opened by the Start menu shortcut `phone-bridge-daemon.exe open` and tray clicks), `src/btaudio.rs` (Bluetooth speaker: A2DP sink via WinRT AudioPlaybackConnection),
  `assets/` (icon art; `icon.ico` is rebuilt by `python assets/make_icons.py`), `src/main.rs` (CLI: pair, install, uninstall, devices, wifi-direct, bt-audio, hidden `tray-preview` = tray alone without the server,
  view, revoke, rotate-key), `src/bin/phone-bridge-daemon.rs` (windowless server)
- State on disk: `%APPDATA%\phone-bridge\` (config.json, cert.der, key.dpapi, wifidirect.dpapi = SSID+passphrase, devices.json, daemon.log)
- Deploy: `cargo build --release` then `target\release\phone-bridge.exe install` (cargo test alone does not rebuild release)
- Check: `cargo test` passes and `cargo build --release` is warning-free
