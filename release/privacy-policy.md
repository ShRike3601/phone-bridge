# Phone Bridge Link privacy policy

Last updated: 11 December 2026

Phone Bridge Link (the Windows app and the Android app) does not collect, store or send any personal
data to its makers or to anyone else. There is no account, no analytics, no advertising and no server.

**What moves, and where.** Files, screen images, clipboard text and notifications move only between
your own phone and your own PC, directly (USB cable, your Wi-Fi, Wi-Fi Direct) or through your own
Tailscale network if you turn that on. Every connection is encrypted with TLS 1.3, and the phone
accepts only the PC it was paired with.

**What stays on your devices.** The PC keeps its encryption key (encrypted by Windows), the list of
paired phones (names and hashed keys), the folders you chose to share and a small activity log
without file names or contents. The phone keeps the paired PC's address and its key (encrypted by
Android). Uninstalling removes them.

**Notifications.** Only if you turn on notification mirroring on the phone. They are shown as Windows
notifications; Windows keeps them in its notification list until they are dismissed or the PC restarts.
Notifications an app marks as secret are never sent.

**Permissions.** Each phone permission (storage, notifications, screen capture, accessibility for
mouse and keyboard) is asked for only when you use the feature that needs it, and is used only for it.

**Children.** Phone Bridge Link is not directed at children and collects nothing from anyone.

**Contact.** Through the Store listing's support link.
