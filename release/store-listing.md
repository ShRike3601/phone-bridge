# Store listing and submission

## One-time setup (you, in a browser)
1. Sign up as an individual developer at https://storedeveloper.microsoft.com (free; Microsoft account + ID check).
2. Partner Center › Apps and games › New product › MSIX or PWA app › reserved name: **Phone Bridge Link**. (done)
3. Product identity copied into `laptop/package/AppxManifest.xml`: Name `ShRike.PhoneBridgeLink`,
   Publisher `CN=9A1AF05F-E928-4F71-93E3-9B0B8D1D794D`, PublisherDisplayName `ShRike`. (done)

## Submission
- Packages: upload `laptop/package/out/PhoneBridge.msix` (unsigned is fine: the Store signs it).
- Pricing: Free. Markets: all (or just yours and your friends').
- Visibility: **Private audience** (only people whose Microsoft account email you add can see it) or
  "Hidden in the Store, link only" if friends can't be listed by email. Public is also possible.
- Age rating: questionnaire; no user-generated content shared with others, no purchases.
- Restricted capability `runFullTrust`, reason: "A desktop app (Win32) that runs a local HTTPS
  server for the user's own paired phone, a tray icon and Windows toasts."
- Privacy policy URL: required. Publish `privacy-policy.md` somewhere public (a public GitHub Gist works).
- Notes for certification: "Needs the companion Android app (sideloaded APK, see the description).
  Without a phone the app opens its window and shows 'No phone paired'. The optional
  'Tailscale only when away' setting changes the start type of the user's own Tailscale service after
  a Windows admin prompt; it is off by default and fully reversible."
- Screenshots: at least one, 1366×768 or larger: the Phone Bridge Link window (Home and Settings pages),
  without real file names.
- Store artwork:
  - Box art (1080×1080): `release/store-assets/box-art-1080x1080.png`
  - App tile icon (300×300): `release/store-assets/app-tile-300x300.png`

## Listing text
**Name:** Phone Bridge Link

**Short description:** Your Android phone and this PC, directly connected. No cloud, no account. (Android only — does not support iPhone/iOS.)

**Description:**
IMPORTANT: Requires an Android phone (Android 10 or newer). Does NOT work with iPhone / iOS.

Phone Bridge Link connects your Android phone to your Windows PC over your own cable, Wi-Fi or
Wi-Fi Direct: nothing goes through anyone's server, and there is no account to make.

- Browse the folders you choose on your PC from your phone, and download or delete files
- Send files both ways: from any app's Share menu, or by dropping them on the Phone Bridge Link window
- View your phone's screen live on the PC, full screen, and take screenshots
- Copy on one, paste on the other
- Find my phone: ring it at full volume, even on silent
- Optional: reach the PC from anywhere through your own Tailscale network

Private by design: everything is end-to-end encrypted (TLS 1.3, the phone pins this PC's key at
pairing), the phone sees only the folders you share, and nothing is collected or sent anywhere.

Needs the Phone Bridge Link companion app on your phone (Android 10 or newer; iPhone/iOS is not supported). It is not on Google Play: download `PhoneBridgeLink.apk` from https://github.com/ShRike3601/phone-bridge/releases/latest/download/PhoneBridgeLink.apk (or scan the "Get Android app" QR code inside this Windows app), then pair by scanning the pairing QR code.

**Search terms:** android companion, wireless transfer, file transfer, screen mirroring, clipboard
