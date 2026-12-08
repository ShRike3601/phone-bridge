# Status: what works and what is next

Tested 2026-12-07 on the real phone (Oppo CPH2797, Android 17) for chunk 1, and on the
emulator (`pb`, Android 15, headless) for everything after. Ranked plan: `roadmap.md`.

Laptop (`%LOCALAPPDATA%\phone-bridge\bin`, starts at logon, ~12–15 MB RAM):
- [x] Pairing (QR/link, one-time 5-min code, burned on any wrong attempt), device tokens hashed, `devices`/`revoke`
- [x] TLS 1.3 only; private key DPAPI-encrypted (`key.dpapi`)
- [x] Browse/download (Range), thumbnails (`/thumb`, incl. video via Windows' thumbnail engine), delete → Recycle Bin
- [x] Receives files from the phone into `Downloads\Phone Bridge` (temp file, then rename; never overwrites)
- [x] Viewer button bar: Back, Home, Recent apps, and a screenshot button (PNG into `Downloads\Phone Bridge`)
- [x] Screen-share viewer on 127.0.0.1:47322 behind a random per-run URL secret
- [x] Windows notifications: phone paired, bad pairing code, screen share started, file received
- [x] "Send to my phone" on every file/folder's right-click menu (Windows 11: Show more options); waits for the phone if it is away
- [x] Sharp icons: `assets/icon.ico` drawn per size by `assets/make_icons.py`
- [x] `phone-bridge install` copies itself to the bin folder and restarts: use it to update
- [x] Clipboard both ways (UTF-8 safe), phone notifications as toasts, `rotate-key --yes`
- [x] Tray icon (2026-12-07): tooltip "Phone Bridge · <phone> connected over USB cable/Wi-Fi/Wi-Fi Direct/Tailscale" (from the `/events` stream's peer address);
  left-click opens the phone screen while sharing, else the menu: Send files to phone…, Show phone screen, Find my phone, Pair a phone…, Play phone audio on this laptop,
  Connect phone audio now, Pause/Resume (phones get 503, `/events` ends; screen share already running is not cut), Quit (back at next logon). Verified: icon is added (log); menu not yet seen on screen
- [~] Laptop as a Bluetooth speaker: daemon calls `AudioPlaybackConnection.StartAsync` for every paired device that can send audio (opt-out: tray toggle,
  file `bt-audio-off`). User steps: pair the phone once in Windows Settings › Bluetooth & devices; then on the phone Media output → the laptop's name
  (or tray › Connect phone audio now). `phone-bridge bt-audio` lists those devices; on this laptop: none paired yet, so untested end to end
- [x] `GET /info`: friendly name ("MSI Crosshair 16 HX AI") from WMI maker + model, cached

Phone app:
- [x] Browse, gallery grid + swipe viewer, open with other apps, breadcrumb title, file-type icons
- [x] Files-app style browser: hold then drag to select several; Save to phone / Delete bar; "Send to laptop" in every app's Share menu
- [x] Status line: route + TLS 1.3 cipher; finds laptop via saved IP → mDNS → subnet scan (all local networks)
- [x] Screen share (H.264, JPEG fallback) in its own window (Edge app mode, Phone Bridge icon); full resolution at up to 120 fps on the USB cable, 1600 px on Wi-Fi; moves between links mid-share
- [x] Laptop mouse & keyboard during a share (opt-in accessibility service): click/hold/drag/wheel, Esc or right-click = Back, middle-click = Home, typing and paste into the focused field
- [x] Always-on "Laptop connected" notification with Disconnect (turns the bridge off) and Reconnect; starts at phone boot and after an app update unless off
- [x] Files sent from the laptop land in Downloads/Phone Bridge (folders keep their tree)
- [x] Links: USB cable (adb tunnel) > Wi-Fi > internet (Tailscale); Auto / USB only / Wi-Fi only / Internet only in Settings; auto moves up to a better link after 2 answers, down at once
- [x] Multi-select (long-press, tap more), sort name/date/size, find in folder, pinch zoom
- [x] Downloads: progress, tap title to cancel, auto-resume after a dropped link; video thumbnails; empty-folder message
- [x] Clipboard send/get buttons; opt-in notification mirroring (Settings › Notification access)
- [x] Reply/Dismiss from the Windows toast (2026-12-07): the phone keeps the last 50 mirrored notifications in memory and answers with the app's own reply action (RemoteInput), no SMS permission; removing it on the phone removes the toast. Verified on the emulator with a test chat app: `reply`/`dismiss` lines → reply text (tab, newline intact) reached the app, dismiss cancelled it, toast left Windows' history. Not yet seen: clicking Send in a real toast (banners didn't pop up on the test desktop; toasts use PowerShell's AUMID, activation fires in the daemon only while it runs)
- [x] Bridge on/off (off = no network at all); optional fingerprint/PIN lock; token Keystore-encrypted
- [x] Internet link through Tailscale (both devices signed in to the same Tailscale account): ranked after Wi-Fi, 1280 px / 30 fps for screen share; "Internet only" in the link menu; "Send to my phone" tested on mobile data (8 MB in ~4 s). A sent file goes to whichever paired phone downloads it first (the virtual test phone is paired too: keep its bridge off)
- [x] New UI (2026-12-07, emulator): home screen (laptop name, link, encrypted badge, Open files, quick-action tiles), Settings screen, file browser with its own sort/find icons; no ⋮ menu; follows dark mode
- [~] Wi-Fi Direct link (no router): the daemon hosts `DIRECT-PB-xxxx` (WinRT autonomous group owner, legacy WPA2; laptop 192.168.137.1) next to the home Wi-Fi;
  `phone-bridge wifi-direct` checks it (verified on this laptop: group starts and stays up). Phone joins it via WifiNetworkSpecifier (local-only, sockets bound),
  only when cable and home Wi-Fi don't answer (auto mode retries a failed join after 15 min), or always in "Wi-Fi Direct only". `install` adds a firewall rule
  (UAC prompt) for TCP 47321 within 192.168.137.0/24 on any profile. Needs re-pairing (SSID/passphrase come in the QR). NOT yet tested phone ↔ laptop.
- [ ] Bluetooth link (see roadmap)

Machine notes: Smart App Control turned off by the owner (blocks unsigned builds). Home Wi-Fi is
Private (firewall rule is Private-only). This router drops multicast between Wi-Fi clients.
Toolchain: rustup; JDK `%LOCALAPPDATA%\jdk\jdk-17.0.21.1+2`; Gradle `%LOCALAPPDATA%\gradle\gradle-8.11.1`;
SDK `%LOCALAPPDATA%\Android\Sdk`; emulator AVD `pb`.

Laptop window (2026-12-08): Start menu "Phone Bridge" opens a window (Home status + Send files /
Phone screen / Find my phone; Phones with pairing QR, "gets files", remove; Shared folders add/remove;
Settings: start at sign-in (on by default), Bluetooth audio, connections, Quit). Crashes go to daemon.log.
Tailscale on demand (2026-12-08): opt-in on the laptop (Settings › "Tailscale only when away", one
admin prompt: service manual start, user may start/stop it, tray app off at sign-in, --unattended);
the phone turns Tailscale's VPN on/off itself (on by default; Settings). Wi-Fi Direct ranks above
home Wi-Fi on phones with STA+STA concurrency. Viewer crops smooth bars (YouTube ambient glow) too.

Sharing (2026-12-08, `release/`):
- [x] Security audit fixed: toasts in-process via WinRT (the PowerShell toast allowed code injection through
  file names), phone asks before sending files other apps hand it, secret notifications skipped, Wi-Fi Direct
  passphrase renewed on unpair and the group only runs while a phone is paired, log capped at 1 MB, key never
  plain on disk, one-time pairing code claimed atomically, no device transfer backup, screen hidden from Recents when locked
- [x] Store package `laptop/package` (MSIX): StartupTask for "Start when I sign in", package toasts, firewall rules
  in the manifest (home networks) + the scoped Wi-Fi Direct rule asked once at first start. No Explorer right-click
  entry in the Store copy (drop files on the window instead). Builds; not yet installed here (test cert needs admin)
- [x] Release-signed APK (versionCode 2); the debug-signed copy on the phone must be uninstalled once (re-pair)
- [ ] Partner Center account, name reservation, Identity values into the manifest, privacy policy at a public URL
- [x] Viewer clicks and typing go only to the phone that is sharing; thumbnails decode at most 4 at once
- [ ] Not fixed from the audit:
  Wi-Fi Direct auto-accepts P2P connection requests (test whether a P2P client gets in without the passphrase)
