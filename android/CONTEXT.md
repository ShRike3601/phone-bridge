# android: Kotlin app

- Reads: `../_shared/rules.md`, `../_shared/protocol.md`
- Code: `app/src/main/java/dev/phonebridge/`: `Api.kt` (pinned HTTPS), `Vault.kt` (Keystore-encrypted token and Wi-Fi Direct passphrase),
  `MainActivity.kt` (screen switching, pairing, finding the laptop, file browser/gallery, tile and settings actions), `HomeScreen.kt` (landing screen: laptop card, Open files, quick-action tiles), `SettingsScreen.kt` (bridge, link mode, lock, forget, about), `Ui.kt` (view-building helpers: cards, rows, top bars, chips), `ScreenService.kt` (screen share), `Links.kt` (link ranking and switching policy), `WifiDirect.kt` (joins the laptop's own network, local-only), `Tailscale.kt` (turns Tailscale on only while away, off when home), `Updater.kt` + `UpdateActivity.kt` (app updates from the laptop), `ShareTile.kt` (Quick Settings tile), `LinkService.kt` (always-on link notification with Disconnect; receives files from the laptop), `Control.kt` (opt-in accessibility service: laptop mouse/keyboard during a share),
  `NotifyService.kt` (opt-in notification mirroring; carries out Reply/Dismiss from the laptop's toast)
- UI: code-built views, no XML layouts, no action bar (theme `App` in `res/values/themes.xml`); palette in `res/values/colors.xml` + `values-night/` (follows dark mode); Material vector icons `res/drawable/ic_*.xml`, tinted in code
- No AndroidX UI; deps: zxing-android-embedded (offline QR), androidx.core (FileProvider)
- Check: `gradle assembleDebug testDebugUnitTest` succeeds; install with `adb install -r app/build/outputs/apk/debug/app-debug.apk`
