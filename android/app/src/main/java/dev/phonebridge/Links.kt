package dev.phonebridge

import android.content.SharedPreferences

/**
 * Which way the phone reaches the laptop. Every link carries the same pinned TLS 1.3 connection.
 *
 * Ranking: USB cable > the laptop's own Wi-Fi Direct group (no router; see [WifiDirect]) > home
 * network (Wi-Fi) > internet (Tailscale, a private WireGuard network between the user's own devices:
 * the laptop's 100.64.0.0/10 address). Wi-Fi Direct goes before home Wi-Fi only on phones that can
 * be on both at once ([directFirst]); on others joining it would cut the phone off its home Wi-Fi.
 * Tailscale is turned on and off as needed by [Tailscale].
 *
 * Policy:
 * - "auto": use the best link that answers. Move UP to a better link only after it answered
 *   [UPGRADE_AFTER] checks in a row (a loose cable must not flap); move DOWN at once when the current
 *   link fails.
 * - Wi-Fi Direct is joined only when the cable and home Wi-Fi don't answer (it can show a system
 *   dialog and costs battery), and left as soon as one of them answers again.
 * - "usb" / "wifi" / "wifidirect" / "internet": only that link. If it drops, wait for it and say so; never silently use another.
 */
object Links {
    const val USB = "127.0.0.1" // the laptop's `adb reverse` tunnel through the cable
    const val UPGRADE_AFTER = 2
    const val CHECK_MS = 4000L
    val MODES = arrayOf("auto", "usb", "wifi", "wifidirect", "internet")

    fun mode(p: SharedPreferences) = p.getString("link", "auto")!!

    fun label(mode: String) = when (mode) {
        "usb" -> "USB cable only"; "wifi" -> "Wi-Fi only"; "wifidirect" -> "Wi-Fi Direct only"; "internet" -> "Internet only (Tailscale)"; else -> "Automatic (best available)"
    }

    /** Tailscale gives every device an address in 100.64.0.0/10. */
    fun isInternet(h: String): Boolean {
        val p = h.split('.').mapNotNull { it.toIntOrNull() }
        return p.size == 4 && p[0] == 100 && p[1] in 64..127
    }

    /** Set by [LinkService] from Android: Wi-Fi Direct can be joined while staying on home Wi-Fi. */
    @Volatile var directFirst = false

    fun rank(h: String?) = when {
        h == null -> 9; h == USB -> 0; isInternet(h) -> 3
        h == WifiDirect.host -> if (directFirst) 1 else 2
        else -> if (directFirst) 2 else 1
    }

    /** Does the laptop answer on [h]? Only joins Wi-Fi Direct automatically when explicitly pinned (no surprise Wi-Fi popups). */
    fun answers(c: android.content.Context, p: SharedPreferences, api: Api, h: String, waitMs: Long = 12_000): Boolean {
        if (h == WifiDirect.host) {
            if (WifiDirect.vpnOn(c)) return false
            if (WifiDirect.network == null) {
                if (mode(p) != "wifidirect") return false
                if (WifiDirect.join(c, p, waitMs) == null) return false
            }
        }
        return api.ping(h)
    }

    /** Home Wi-Fi: any address that isn't the cable, the Wi-Fi Direct group or Tailscale. */
    fun isHome(h: String) = h != USB && h != WifiDirect.host && !isInternet(h)

    fun name(h: String) = when { h == USB -> "USB cable"; h == WifiDirect.host -> "Wi-Fi Direct"; isInternet(h) -> "Internet (Tailscale)"; else -> "Wi-Fi" }

    /** Addresses to try, best first, that the chosen mode allows. */
    fun candidates(p: SharedPreferences): List<String> {
        val saved = p.getString("hosts", "")!!.split(',').filter { it.isNotEmpty() && it != USB && it != WifiDirect.host }
        val direct = if (WifiDirect.configured(p)) listOf(WifiDirect.host) else emptyList()
        val all = (listOf(USB) + saved + direct).sortedBy { rank(it) } // stable: keeps the saved order within a rank
        return when (mode(p)) {
            "usb" -> listOf(USB)
            "wifi" -> all.filter { isHome(it) }
            "wifidirect" -> direct
            "internet" -> all.filter { isInternet(it) }
            else -> all
        }
    }

    /** Links that would beat [current] in auto mode (empty when pinned or already on the best). */
    fun better(p: SharedPreferences, current: String?) =
        if (mode(p) == "auto") candidates(p).filter { rank(it) < rank(current) } else emptyList()

    /** Remember the laptop's addresses (it reports them on `/addrs`), newest first. */
    fun learn(p: SharedPreferences, addrs: List<String>) {
        val old = p.getString("hosts", "")!!.split(',').filter { it.isNotEmpty() }
        // Keep every Tailscale address: it is the one that works from anywhere.
        val merged = (addrs + old).distinct().let { l -> (l.filter { isInternet(it) } + l.filterNot { isInternet(it) }.take(6)) }
        p.edit().putString("hosts", merged.joinToString(",")).apply()
    }

    fun lostMessage(mode: String, ssid: String? = null) = when (mode) {
        "usb" -> "USB cable link lost: waiting for it.\nPlug in the cable (USB debugging on), or change the link in Settings."
        "wifi" -> "Wi-Fi link lost: waiting for your PC on Wi-Fi."
        "wifidirect" -> "Could not connect to Wi-Fi Direct${ssid?.let { " ($it)" } ?: ""}.\nMake sure Wi-Fi is on, Tailscale VPN is off, and if you removed a phone on your PC, re-pair once (PC network name rotates when a phone is removed)."
        "internet" -> "Internet link lost: waiting for your PC.\nIs Tailscale on, on both the phone and the PC?"
        else -> "PC not reachable on any link."
    }
}
