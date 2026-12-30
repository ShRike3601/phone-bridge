# Phone Bridge Link: how to install (`v1.6.1`)

You need a **Windows 10/11 PC** and an **Android phone (Android 10 or newer)**. Does **not** work with iPhone / iOS.

## On the PC
1. Open the Microsoft Store link and click **Install**.
2. Open **Phone Bridge Link** from the Start menu. Windows asks once to allow it on the Wi-Fi Direct link: choose **Yes**. It starts quietly when you sign in (toggle in **Settings**).

## On the phone
1. Scan the **Get Android app** QR code inside the PC app (or download `PhoneBridgeLink.apk` directly from [releases/latest/download/PhoneBridgeLink.apk](https://github.com/ShRike3601/phone-bridge/releases/latest/download/PhoneBridgeLink.apk)).
2. Allow installing from your browser/Files app for this once, then tap **Install**. If Google Play Protect says it doesn't recognize the app, tap **More details › Install anyway**.
3. Open **Phone Bridge Link** on your phone.

## Pair them (once)
1. On the PC: **Phones › Pair a phone**. A one-time QR code appears for 5 minutes (and starts the laptop's offline Wi-Fi Direct network automatically).
2. On the phone: tap the scan button and scan the QR code. Pairing tries USB → Wi-Fi/hotspot → Wi-Fi Direct automatically.
3. Choose what each side shares:
   - **PC → Phone:** **Shared folders › Add folder** (with per-folder **Read-only** switch).
   - **Phone → PC:** Android **Settings › Folders shared with PC** — pick specific folders or opt in to **All files access**, and choose **Viewer (read-only)** or **Editor (read, upload, rename & delete)** mode.

## Good to know
- Your phone appears in **Windows File Explorer** above `This PC` automatically (toggle in **Settings › Show phone in File Explorer**).
- Works over USB cable, home Wi-Fi, mobile hotspot, offline Wi-Fi Direct, or optional Tailscale when away.
- Android **Settings** also includes link mode, Tailscale on demand, fingerprint/PIN app lock, and phone display name.
- Remove a phone any time from **PC › Phones › Remove**.
- In-app **Feedback** lets you send bug reports or feature ideas; Store ratings stay inside Microsoft Store.
