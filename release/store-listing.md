# Store listing and submission (v1.6.1)

## Exact files to upload to Microsoft Partner Center
- **Package (MSIX, v1.6.1.0):** `laptop/package/out/PhoneBridge.msix`
- **Box art (1080×1080):** `release/store-assets/box-art-1080x1080.png`
- **App tile icon (300×300):** `release/store-assets/app-tile-300x300.png`
- **Privacy policy (paste or host at public URL):** `release/privacy-policy.md`
- **Companion Android APK (v1.6.1, versionCode 17):** `android/app/build/outputs/apk/release/app-release.apk` (publish to GitHub Releases `latest` as `PhoneBridgeLink.apk` when ready!)

## Fields to update in Partner Center
- **Product Name:** `Phone Bridge Link`
- **Short description:**
  Your Android phone (10+) and Windows PC, directly connected. No cloud, no account. Not compatible with iPhone/iOS.

- **What's new in v1.6.1:**
  - Phone now appears in Windows File Explorer above This PC via Windows Cloud Files (on-demand loading, zero wasted disk space).
  - Optional All files access on Android plus Google Drive-style Viewer (read-only) and Editor (read & write) permissions enforced on the phone.
  - Offline Wi-Fi Direct pairing fallback for mobile hotspots and router-free setups.
  - Native Microsoft Store review popup (2nd open after install/update, with Remind me later & No thanks) and opt-in in-app feedback ticket form.
  - Major performance and security improvements: cached daemon state, lightweight mic meter poll, debounced File Explorer sync, expanded executable/active-content blocklist, and capped preview cache.

- **Description:**
  IMPORTANT: Requires an Android phone (Android 10 or newer). Does NOT work with iPhone / iOS.

  Phone Bridge Link connects your Android phone to your Windows PC over your own USB cable, Wi-Fi, mobile hotspot, or Wi-Fi Direct. Nothing goes through anyone's server, and there is no account to make.

  - Browse your PC's shared folders from your phone (with per-folder read-only controls)
  - Browse your phone right inside Windows File Explorer (above This PC) or the built-in Phone files explorer with live photo/video thumbnails, quick preview, and multi-select
  - Optional All files access on Android with Google Drive-style Viewer (read-only) and Editor (read, upload, rename & delete) modes enforced directly on your phone
  - Send files both ways with a live Windows-style transfer progress dialog (speed graph, ETA, Show in folder, remove & clear controls)
  - Phone Camera (OBS Virtual Camera ready) & Phone Microphone (VB-Cable ready) for Zoom, Meet, Teams, and Discord
  - View your phone's screen live on your PC and take screenshots
  - Two-way clipboard sync and Find my phone (rings even on silent)
  - Optional Tailscale on demand to reach your PC when away from home

  Private by design: every connection is end-to-end encrypted (TLS 1.3 with certificate pinning), paired phones authenticate with hashed tokens, there is zero background telemetry, and nothing leaves your PC automatically. Optional bug reports or feature suggestions you explicitly submit are sent once over HTTPS.

  Needs the free Phone Bridge Link companion app on your phone (Android 10 or newer; iPhone/iOS is not supported). Scan the "Get Android app" QR code inside this Windows app, then pair by scanning the pairing QR code (falls back to offline Wi-Fi Direct automatically).

- **Search terms:** android companion, wireless transfer, file explorer sync, phone webcam, screen mirroring, clipboard

- **Notes for certification:**
  Requires the companion Android app (sideloaded APK from the GitHub Releases link in the description / in-app QR code). Without a phone paired, the app opens its window cleanly and displays "No phone paired yet". File Explorer integration uses per-user Windows Cloud Files (`cfapi`) with zero kernel drivers or admin prompts. Optional "Tailscale only when away" and "Wi-Fi Direct firewall rule" ask for a standard Windows UAC prompt only if clicked. Feedback ticket submission is strictly opt-in and sends nothing unless the user explicitly clicks Send.

- **Restricted capability `runFullTrust` reason:**
  Win32 desktop background app providing a local TLS 1.3 server for the user's paired Android phone, a system tray icon, Windows toast notifications, and a per-user Cloud Files sync root in File Explorer.
