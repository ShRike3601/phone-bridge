# Phone Bridge Link privacy policy

Last updated: 30 December 2026

Phone Bridge Link (the Windows app and the Android app) does not collect telemetry, run analytics,
show advertising, or send your files or personal data to any server. There is no account to make.

**What moves, and where.** Files, screen images, camera/mic streams, and clipboard text move only
between your own phone and your own PC, directly (USB cable, your Wi-Fi, Wi-Fi Direct) or through
your own Tailscale network if you turn that on. Every connection is encrypted with TLS 1.3, and the
phone accepts only the PC it was paired with.

**Optional in-app feedback.** Nothing is ever sent in the background. If you explicitly open
**Send feedback** on the PC and click **Send ticket**, the message you typed (plus optional basic
diagnostics such as app version, link type, and Android version — never filenames, logs, IPs, or
keys) is sent once over HTTPS to our feedback intake endpoint so the developer can review it.
Star ratings use Microsoft Store's built-in rating prompt.

**What stays on your devices.** The PC keeps its encryption key (encrypted by Windows), the list of
paired phones (names and hashed keys), the folders you chose to share, and a small activity log
without file names or contents. Phone file previews are stored temporarily in RAM/temp cache and
wiped when the app starts or quits. The phone keeps the paired PC's address and its key (encrypted
by Android). Uninstalling removes them.

**Permissions.** Each phone permission (folder access, optional All files access, screen capture,
camera, microphone) is off until you explicitly enable it and is used only for the feature you turn
on. Every shared folder and All files access supports **Viewer (read-only)** or **Editor
(read & write)** permissions enforced directly on the phone.

**Children.** Phone Bridge Link is not directed at children and collects no automatic data from anyone.

**Contact.** Use **Send feedback** inside the Windows app or the Store listing's support link.
