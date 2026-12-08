# phone-bridge: entry file

Private replacement for Microsoft Phone Link: a Rust background program on the Windows laptop
plus an Android app (Oppo Find X9). Offline-first, end-to-end encrypted, no cloud, no Play Store.
Recipe: two code shelves (laptop/, android/) sharing one rule shelf (_shared/).

## Where things live

| Task | Go to |
|---|---|
| Rules every change must follow (privacy, phone access) | `_shared/rules.md` |
| Laptop daemon + CLI (Rust) | `laptop/CONTEXT.md` |
| Android app (Kotlin) | `android/CONTEXT.md` |
| Wire protocol between the two | `_shared/protocol.md` |
| What is done / next | `_shared/status.md` |
| Sharing it: Store package, listing, privacy policy, friend how-to | `release/CONTEXT.md` |

## Build

- Laptop: `cd laptop && cargo build --release && cargo test`
- Android: `cd android && gradle assembleDebug` (JAVA_HOME and gradle paths: `_shared/status.md`) → `app/build/outputs/apk/debug/app-debug.apk`
