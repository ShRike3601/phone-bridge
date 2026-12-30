# Phone Bridge Link (`v1.6.1`)

Your **Android phone (Android 10+)** and **Windows 10/11 PC**, directly connected: files,
File Explorer sync, camera/mic, screen share, and clipboard. No cloud, no account, no server.

> **Compatibility:** Android 10 or newer only. **Not compatible with iPhone / iOS.**

- **Latest Release (`v1.6.1`):** [releases/latest](https://github.com/ShRike3601/phone-bridge/releases/latest)
- **Android APK (`PhoneBridgeLink.apk`):** [Download latest APK](https://github.com/ShRike3601/phone-bridge/releases/latest/download/PhoneBridgeLink.apk)
- **Privacy policy (for Microsoft Store):** [release/privacy-policy.md](https://github.com/ShRike3601/phone-bridge/blob/main/release/privacy-policy.md)
- **Install guide (for friends):** [release/friends.md](release/friends.md)
- **Feedback Worker (Option A — manual review queue):** [release/feedback-worker/README.md](release/feedback-worker/README.md)

## What it does
- **Phone in Windows File Explorer:** pinned above `This PC` via per-user Windows Cloud Files (`cfapi`) — files load on demand with zero wasted disk space
- **Built-in Phone files explorer:** live photo/video thumbnails, resizable grid/list views, quick preview (images, video, audio, PDF, CSV, Office), double-click to open in Windows default apps, multi-select, and executable/active-content safety blocking
- **All files access + Viewer / Editor permissions:** share individual folders or opt in to All files access on Android, with Google Drive-style **Viewer (read-only)** and **Editor (read, upload, rename & delete)** modes enforced directly on the phone
- **Fast two-way file transfers:** send from Android's Share menu or drop files on the PC window, with a live Windows-style transfer progress dialog (speed graph, ETA, Show in folder, remove & clear controls)
- **Phone Camera & Microphone:** live preview + OBS Virtual Camera stream URL and VB-Cable audio output for Zoom, Google Meet, Teams, and Discord
- **Screen mirroring:** live phone screen on your PC with full screen and screenshot capture
- **Everyday tools:** two-way clipboard sync, Find my phone (rings even on silent), and custom phone nicknames
- **Links, best first:** USB cable, Wi-Fi Direct (automatic offline fallback even during pairing on mobile hotspots), home Wi-Fi, and optional Tailscale only while away

## How it stays private
- **TLS 1.3** on every link; the phone pins the PC's certificate at pairing (one-time 5-minute QR code, burned on any wrong attempt)
- Paired phones authenticate with a unique token stored only as a SHA-256 hash; unpair a phone and its access stops immediately
- **Zero telemetry, analytics, or ads:** nothing leaves your PC automatically; logs hold no file names or contents, and preview caches are wiped on start and quit
- **Opt-in feedback only:** if you explicitly click **Send feedback → Send ticket**, only the text you typed (and optional basic diagnostics: app version, link type, Android version — never filenames, logs, IPs, or tokens) is sent once over HTTPS to the developer's review queue (`needs-review`)
- Star ratings use Microsoft Store's native in-app rating popup (2nd open after install/update, with **Rate now**, **Remind me later**, and **No thanks**)

## Parts
| Folder | What |
|---|---|
| `laptop/` | Windows app in Rust: TLS 1.3 server, Cloud Files Explorer sync, tray icon, WebView2 UI ([CONTEXT](laptop/CONTEXT.md)) |
| `android/` | Android app in Kotlin ([CONTEXT](android/CONTEXT.md)) |
| `_shared/` | Wire protocol, rules, status, roadmap |
| `release/` | Store package notes, listing, privacy policy, icons, and Cloudflare feedback Worker |

Build: `cd laptop && cargo build --release && cargo test` · `cd android && gradle testDebugUnitTest assembleRelease`
(details in [AGENTS.md](AGENTS.md)).
