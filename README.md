# Phone Bridge

Your Android phone and your Windows PC, directly connected: files, screen, notifications and
clipboard. No cloud, no account, no server: a private alternative to Microsoft Phone Link.

- **Privacy policy:** [release/privacy-policy.md](release/privacy-policy.md)
- **Install it (for friends):** [release/friends.md](release/friends.md)

## What it does
- Browse the folders you share on the PC from the phone; download, delete (to the Recycle Bin)
- Send files both ways: the phone's Share menu, or drop files on the PC window
- See and control the phone's screen on the PC (mouse, keyboard, full screen, turns with the phone)
- Phone notifications on the PC, with Reply and Dismiss
- Clipboard both ways, Find my phone, the PC as a Bluetooth speaker for the phone
- Links, best first: USB cable, Wi-Fi Direct, home Wi-Fi, and your own Tailscale network only while away

## How it stays private
- TLS 1.3 on every link; the phone pins the PC's certificate when it pairs (QR code, one-time 5-minute code)
- Phones log in with a key the PC stores only as a hash; remove a phone and its key stops working
- The phone sees only the folders you add, nothing else on the PC
- Nothing is collected or sent anywhere; logs hold no file names or contents

## Parts
| Folder | What |
|---|---|
| `laptop/` | Windows app in Rust: HTTPS server, tray icon, the Phone Bridge window ([CONTEXT](laptop/CONTEXT.md)) |
| `android/` | Android app in Kotlin ([CONTEXT](android/CONTEXT.md)) |
| `_shared/` | Wire protocol, rules, status, roadmap |
| `release/` | Microsoft Store package notes, listing, privacy policy |

Build: `cd laptop && cargo build --release` · `cd android && gradle assembleRelease`
(details in [AGENTS.md](AGENTS.md)).
