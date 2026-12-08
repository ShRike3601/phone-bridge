# Rules: constraints every change follows

1. Privacy first. No telemetry, no analytics, no third-party servers, no Google Play Services.
   Any relay/internet path must be end-to-end encrypted and opt-in.
2. The phone trusts the laptop only by the certificate fingerprint from pairing; the laptop
   trusts the phone only by a bearer token it issued (stored hashed). No unauthenticated
   route except `/pair` with a one-time, 5-minute code.
3. The laptop serves files only under `roots` in `%APPDATA%\phone-bridge\config.json`
   (default: Desktop, Documents, Downloads, Pictures, Videos, Music). Never the whole profile.
4. Laptop program stays light: no console window, current-thread runtime, starts at logon.
5. Phone over USB/adb: install the app and read its own logs only. Never browse the user's
   personal files or photos.
6. Sideloaded debug APK is fine; no Play Store.
