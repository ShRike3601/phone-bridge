# Protocol: laptop ⇄ phone over HTTPS

Transport: HTTPS, TLS 1.3 only, on port 47321 (config), self-signed cert, pinned by SHA-256 (base64url, no pad).
Discovery: mDNS `_phonebridge._tcp`, instance `pb-<first 8 chars of fingerprint>`.

Pairing QR / deep link: `phonebridge://pair?h=<ipv4,...>&p=<port>&f=<fingerprint>&t=<one-time code>&w=<ssid>&k=<passphrase>`
(`w`/`k`: the laptop's Wi-Fi Direct network, letters/digits/`-` only so never escaped; the phone keeps `k` Keystore-encrypted;
`h` leaves out the group address because it only answers once the phone has joined. A link without `w`/`k` = no Wi-Fi Direct.)

| Route | Auth | Request | Response |
|---|---|---|---|
| `POST /pair` | one-time code | `{"token","name"}` | `{"token"}` (device token) |
| `GET /roots` | Bearer | | `[Entry]` |
| `GET /addrs` | Bearer | | `["192.168.0.5", "192.168.137.1", "100.101.102.103"]`: the laptop's IPv4 addresses (incl. its Wi-Fi Direct group while up); the phone saves them (Tailscale's 100.64.0.0/10 one works from anywhere) |
| `GET /info` | Bearer | | `{"name": "Contoso Laptop 15", "host": "DESKTOP-EXAMPLE"}`: friendly name from WMI maker + model (computer name if none), cached; the phone saves `name` for its home screen. Older laptops answer 404 |
| `GET /list?path=` | Bearer | | `[Entry]`, folders first |
| `GET /file?path=` | Bearer | Range supported | file bytes |
| `GET /thumb?path=` | Bearer | | JPEG ≤320 px, EXIF-upright; videos/HEIC via Windows' thumbnail engine; 415 if none |
| `POST /delete` | Bearer | `{"path"}` | 200; moves to Recycle Bin; roots refused |
| `POST /upload?name=` | Bearer | raw file body | `{"saved"}`; into `Downloads\Phone Bridge`, never overwrites |
| `POST /screen264` | Bearer | stream of `[u32 BE len][type 0 config/1 key/2 delta][u64 µs][H.264 Annex-B]` | 200 when the phone stops |
| `GET /input` | Bearer | | open-ended stream of control lines (below), held by the phone while it shares |
| `GET /events` | Bearer | | open-ended stream, held by the phone while the bridge is on; offers go only to the phone picked with `phone-bridge send-to <name>` (default: the first paired), others get only pings: `file <id>\t<name>\t<size>` (`\t` = tab) per file the laptop sends (`name` may hold `/` for folders), `ping` every 20 s, `ring` = Find my phone (not kept: only a connected phone rings); to the phone that sent the notification (whatever `send-to` says): `reply <key>\t<text>` / `dismiss <key>` from its toast (`key` and `text` escaped `\\` `\n` `\r` `\t` so they stay on one line) |
| `GET /outbox?id=` | Bearer | Range supported | bytes of a file the laptop user sent; 404 once taken |
| `POST /outbox/done?id=` | Bearer | | 200; the phone saved it, stop offering |
| `POST /screen` | Bearer | stream of `[u32 BE len][JPEG]` (fallback: phone has no H.264 encoder) | 200 when the phone stops |
| `GET /clipboard` | Bearer | | laptop clipboard text (only when the phone asks) |
| `POST /clipboard` | Bearer | text, ≤1 MB | 200; sets the laptop clipboard |
| `POST /notify` | Bearer | `{"app","title","text","key","canReply"}` | 200; shown as a Windows toast (Dismiss, plus a reply box when `canReply`), content never logged; a repost with the same content is not shown again |
| `POST /notify/removed` | Bearer | `{"key"}` | 200; the notification went away on the phone: its toast is removed |

Links: the same TLS port is reached over Wi-Fi (laptop IP), the internet through Tailscale (laptop's 100.x address), the USB cable (`127.0.0.1` on the phone,
forwarded by `adb reverse tcp:<port> tcp:<port>`, which the daemon sets up for every authorized phone), or Wi-Fi Direct: the daemon hosts its
own WPA2 network (`DIRECT-PB-xxxx`, autonomous group owner in legacy mode, laptop at `192.168.137.1`) next to the home Wi-Fi; the phone joins it
as a local-only network and binds only Phone Bridge sockets to it. Phone ranking: USB > Wi-Fi Direct > Wi-Fi > Tailscale on phones that can stay on home Wi-Fi while joined (Android's STA+STA local-only concurrency), else USB > Wi-Fi > Wi-Fi Direct > Tailscale. Tailscale on demand: the phone sends Tailscale's own `com.tailscale.ipn.CONNECT_VPN` / `DISCONNECT_VPN` broadcasts (to `com.tailscale.ipn/.IPNReceiver`) when no home link answers / one answers again; the laptop starts/stops the Tailscale service on the same signal (`laptop/src/tailscale.rs`).

Explorer's "Send to my phone" runs `phone-bridge-daemon.exe send <path>`, which posts the path to
`http://127.0.0.1:47322/<secret>/send` (the base URL is kept in `%APPDATA%\phone-bridge\local.url`). The viewer page also posts dropped files to `<secret>/drop?name=` (body = the file), and `phone-bridge ring` / the tray post to `<secret>/ring`.

Screen viewer (laptop only): `http://127.0.0.1:47322/<random secret>/view264` (or `/view` for JPEG), opened
automatically; the link is kept in `%APPDATA%\phone-bridge\viewer.url` so `phone-bridge view` can reopen it.

Control lines (viewer window → `POST /<secret>/input` on the viewer port → `GET /input` → phone), one per line,
`x y` as 0..1 of the screen: `down x y`, `move x y`, `up x y`, `scroll x y dy`,
`key back|home|recents|notifications|enter|backspace|delete|left|right|up|down|shift-left|shift-right|shift-up|shift-down|tab|selectall|copy|cut|volup|voldown`,
`text <chars>`. A drag follows the mouse live on the phone (`down`, then each `move` extends the stroke).

`Entry = {name, path, dir, size, modified}`; `path` is opaque, send it back as-is.
