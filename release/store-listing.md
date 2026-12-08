# Store listing and submission

## One-time setup (you, in a browser)
1. Sign up as an individual developer at https://storedeveloper.microsoft.com (free; Microsoft account + ID check).
2. Partner Center › Apps and games › New product › MSIX or PWA app › reserve the name "Phone Bridge"
   (if taken, pick another and change `DisplayName` in `laptop/package/AppxManifest.xml`).
3. Product management › Product identity: copy `Package/Identity/Name` and `Package/Identity/Publisher`
   into `<Identity Name=… Publisher=…>` in `laptop/package/AppxManifest.xml`. Rebuild the package.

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
- Screenshots: at least one, 1366×768 or larger: the Phone Bridge window (Home and Settings pages),
  without real file names.

## Listing text
**Name:** Phone Bridge

**Short description:** Your Android phone and this PC, directly connected. No cloud, no account.

**Description:**
Phone Bridge connects your Android phone to your Windows PC over your own cable, Wi-Fi or
Wi-Fi Direct: nothing goes through anyone's server, and there is no account to make.

- Browse the folders you choose on your PC from your phone, and download or delete files
- Send files both ways: from any app's Share menu, or by dropping them on the Phone Bridge window
- See and control your phone's screen on the PC, full screen, with mouse and keyboard
- Phone notifications on the PC, with Reply and Dismiss
- Copy on one, paste on the other
- Find my phone: ring it at full volume, even on silent
- Optional: reach the PC from anywhere through your own Tailscale network

Private by design: everything is end-to-end encrypted (TLS 1.3, the phone pins this PC's key at
pairing), the phone sees only the folders you share, and nothing is collected or sent anywhere.

Needs the Phone Bridge app on the phone (Android 8 or newer). It is not on Google Play: ask the
person who invited you for it, then pair by scanning the QR code in this app.

**Search terms:** phone link, android, file transfer, screen mirroring, notifications
