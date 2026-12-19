# release: getting Phone Bridge Link to other people

| File | What |
|---|---|
| `store-listing.md` | Text to paste into Partner Center, and the submission steps |
| `privacy-policy.md` | The privacy policy (the Store needs it at a public URL) |
| `friends.md` | What a friend does to install both halves; send it with the APK |

Build the laptop package: `cd laptop && cargo build --release && powershell -File package\build.ps1`
→ `laptop/package/out/PhoneBridge.msix` (upload unsigned; `-Test` signs a copy for this PC only).
Build the phone app: `cd android && gradle assembleRelease` → `app/build/outputs/apk/release/app-release.apk`,
signed with the release key in `%LOCALAPPDATA%\phone-bridge-signing\release.p12` (password in
`~/.gradle/gradle.properties`). Losing that key means friends must uninstall and re-pair: back it up.
