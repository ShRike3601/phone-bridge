# Roadmap: improvements, ranked by value for effort

Status marks: [x] done · [~] in progress · [ ] planned. Ranked within each group.

## Security
- [x] TLS 1.3 only; laptop cert pinned by SHA-256; per-device bearer tokens stored hashed; `revoke`
- [x] Files only under configured roots; symlink/junction escapes blocked (tested); roots can't be deleted; no rename (removed 2026-12-07)
- [x] Delete = Recycle Bin, never permanent
- [x] Screen viewer is loopback-only behind a random per-run secret, so web pages and other Windows users can't watch
- [x] Log failed logins; slow down repeated bad pairing codes
- [x] Phone: keep the device token encrypted with an Android Keystore key (not plain prefs)
- [x] Phone: optional fingerprint/face lock before the app opens (BiometricPrompt)
- [x] Laptop: encrypt `key.der` with Windows DPAPI so a copied state folder is useless elsewhere
- [x] Laptop: Windows notification when a phone pairs or starts screen share
- [x] `phone-bridge rotate-key --yes` (new cert; phones re-pair)

## Features / quality of life
- [x] "Send to laptop" from any app's Share menu (photos, files) → laptop `Downloads\Phone Bridge`
- [x] Bridge on/off switch in the app (off = no network activity at all)
- [x] Download progress in the title; tap to cancel; auto-resume with HTTP Range after a dropped link
- [x] Sort (name/date/size) and search within a folder
- [x] Notification mirroring phone → laptop (opt-in, NotificationListenerService)
- [x] Clipboard send phone ⇄ laptop (manual button, never automatic)
- [x] Quick Settings tile for screen share
- [x] Video thumbnails (Windows' thumbnail engine), HEIC photos (viewer: Android; thumbnail: needs Windows HEIF extension)
- [x] Screen share: H.264 from the phone's encoder, decoded by the browser (WebCodecs); JPEG fallback
- [x] USB cable link (adb reverse tunnel; laptop sets it up when a phone with USB debugging is plugged in)
- [x] Link policy: auto (best link, upgrade after 2 answers, drop at once) or pinned link that waits; see `android/.../Links.kt`
- [~] Links without the home router: Wi-Fi Direct (in progress); Bluetooth later (hotspot works today)
- [x] Internet link through Tailscale (WireGuard, end-to-end encrypted, opt-in)

## Next (planned 2026-12-07, after the UI overhaul and Wi-Fi Direct)
Ranked by value for effort. S/M/L = rough size.

Fix what is rough today
1. [ ] Live drags (S): send the stroke while the mouse moves (`GestureDescription.continueStroke`), so scrolling lists and maps follows the mouse instead of jumping on release
2. [ ] More keys (S): arrows up/down, Tab, Ctrl+A/C/X/Z, Shift-select, volume up/down buttons in the viewer bar
3. [ ] Paired-devices list (S): name each phone, show it on the laptop (`phone-bridge devices` + home screen); "Send to my phone" picks one phone, so a second paired device (like the test emulator) can't take the files
4. [x] Rotation and fold (S): the viewer window turns to landscape when the phone does, and keeps the right touch mapping; the phone's own black bars around a film are cropped; full-screen button

Laptop side, Phone Link parity
5. [x] Tray icon (M): tooltip = phone + link; menu: Send files, Show phone screen, Find my phone, Pair, phone audio, Pause/Resume, Quit (`src/tray.rs`). Battery and Get clipboard skipped (phone-side work / phone pushes)
6. [x] Drag and drop into the phone window (S): drop files on the screen window to send them to the phone
7. [x] Reply to phone notifications from the Windows toast (M): uses the notification's own reply action (RemoteInput), so it works for any messaging app without SMS permissions; dismissing on one side dismisses on the other
8. [~] Phone audio on the laptop (M): done as a Bluetooth speaker instead: the laptop is an A2DP sink (WinRT `AudioPlaybackConnection`, `src/btaudio.rs`), so it appears in the phone's own Media output. Needs a test with the phone paired over Bluetooth. (Old plan, if ever needed: `AudioPlaybackCapture` → WebCodecs in the viewer)
9. [x] Find my phone (S): ring the phone at full volume from the laptop, even on silent
10. [-] (dropped by the user) Recent photos on the laptop (M, opt-in): newest phone photos in a laptop window, only after the user turns it on (respects "never browse my photos" unless I ask)

Reliability and updates
11. [ ] Update the app from the laptop (M): the laptop serves the newest APK over the bridge, the phone offers "Update available" (Android installs it after one tap); no adb or cable needed. Needs a fixed signing key, kept DPAPI-encrypted on the laptop
12. [ ] Adaptive screen-share quality (M): lower bitrate/size when frames back up (Tailscale on mobile data), raise when there's room
13. [ ] Battery check (S): measure the always-on link's drain over a day on the real phone; lengthen the keep-alive if it's high
14. [ ] End-to-end self-test (M): one command that pairs the emulator, sends/receives a file, shares the screen and checks frames, used before every release

Privacy and security
15. [ ] Self-hosted coordination (M): support Headscale so the internet link doesn't depend on Tailscale's company servers
16. [ ] Read-only roots (S): mark a laptop folder as view/download-only from the phone
17. [ ] Access log view (S): `phone-bridge log` shows what the phone did (opened, downloaded, deleted) with times, names only on request

Later, bigger
18. [ ] Bluetooth link (L): slow fallback for clipboard and notifications when no network exists
19. [ ] Laptop files offline on the phone (L): pin a folder to keep a synced copy on the phone

## UI (Material/Android best practice)
- [x] Gallery grid with thumbnails, full-screen swipe viewer, readable breadcrumb title
- [x] Destructive actions behind confirm dialogs and the overflow menu
- [x] System light/dark + accent colours (DeviceDefault.DayNight), ≥48 dp touch targets, empty-state messages
- [x] Pinch-to-zoom in the picture viewer
- [x] Multi-select (long-press then tap more) for save/delete of several items
