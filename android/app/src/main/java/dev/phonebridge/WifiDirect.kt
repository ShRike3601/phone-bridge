package dev.phonebridge

import android.content.Context
import android.content.SharedPreferences
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.Uri
import android.net.wifi.WifiNetworkSpecifier
import java.net.Inet4Address

/**
 * Wi-Fi Direct link: the laptop hosts its own WPA2 network (SSID + passphrase from pairing), so the
 * phone reaches it with no router. Joined with a [WifiNetworkSpecifier] request: a local-only network
 * that never becomes the phone's default (normal Wi-Fi / mobile data keep carrying everything else).
 * Only Phone Bridge sockets are bound to it ([Api] does that for [host]).
 *
 * [LinkService] owns the request: it joins only when needed and releases when a better link answers.
 * Android asks the user once ("connect to DIRECT-PB-…?"); later joins of the same network are silent.
 */
object WifiDirect {
    /** The laptop's address on its group: Windows' sharing subnet. Updated from the network's gateway on join. */
    @Volatile var host = "192.168.137.1"
    @Volatile var network: Network? = null
    private var callback: ConnectivityManager.NetworkCallback? = null
    private var failedAt = 0L
    /** Auto mode: after a failed join (laptop not in range), don't ask Android again for this long. */
    private const val RETRY_MS = 15 * 60_000L

    fun configured(p: SharedPreferences) = p.contains("wd_ssid")

    /** WPA2 limits: SSID 1–32 bytes, passphrase 8–63 printable ASCII characters. */
    fun valid(ssid: String?, pass: String?) =
        ssid != null && pass != null && ssid.toByteArray().size in 1..32 && pass.length in 8..63 && pass.all { it in ' '..'~' }

    /** From the pairing link's `w` (SSID) and `k` (passphrase). A laptop without them clears the old ones. */
    fun fromPairing(p: SharedPreferences, u: Uri) {
        val ssid = u.getQueryParameter("w")
        val pass = u.getQueryParameter("k")
        if (valid(ssid, pass)) {
            p.edit().putString("wd_ssid", ssid).apply()
            Vault.putSecret(p, "wd_pass", pass!!)
        } else p.edit().remove("wd_ssid").remove("wd_pass_enc").apply()
    }

    /**
     * The joined group, joining first if needed (blocks up to [waitMs]; may show Android's one-time
     * approval dialog). Pinned "wifidirect" mode keeps the request open so Android joins whenever the
     * laptop comes in range; auto mode gives up after [waitMs] and waits [RETRY_MS] before asking again.
     */
    fun join(c: Context, p: SharedPreferences, waitMs: Long = 30_000): Network? {
        network?.let { return it }
        if (!configured(p)) return null
        val pinned = Links.mode(p) == "wifidirect"
        synchronized(this) {
            if (callback == null) {
                if (!pinned && System.currentTimeMillis() - failedAt < RETRY_MS) return null
                val pass = Vault.getSecret(p, "wd_pass") ?: return null
                val spec = WifiNetworkSpecifier.Builder().setSsid(p.getString("wd_ssid", "")!!).setWpa2Passphrase(pass).build()
                val req = NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) // the group has no internet: that's fine
                    .setNetworkSpecifier(spec)
                    .build()
                val cb = object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(n: Network) { network = n }
                    override fun onLinkPropertiesChanged(n: Network, lp: LinkProperties) { gateway(lp)?.let { host = it } }
                    // Android doesn't rejoin a lost specifier network (laptop restarted, out of range): drop the
                    // request so the next join() asks again (silent once approved).
                    override fun onLost(n: Network) { if (network == n) { network = null; c.mainExecutor.execute { release(c) } } }
                    override fun onUnavailable() { synchronized(this@WifiDirect) { if (callback == this) callback = null }; failedAt = System.currentTimeMillis() }
                }
                callback = cb
                cm(c).requestNetwork(req, cb)
            }
        }
        val end = System.currentTimeMillis() + waitMs
        while (network == null && callback != null && System.currentTimeMillis() < end) {
            try { Thread.sleep(250) } catch (e: InterruptedException) { Thread.currentThread().interrupt(); break } // caller wants to stop
        }
        if (network == null && !pinned) { release(c); failedAt = System.currentTimeMillis() }
        return network
    }

    /** Leave the group (a better link answered, the mode changed, or the bridge is off). */
    fun release(c: Context) {
        val cb = synchronized(this) { callback.also { callback = null } } ?: return
        network = null
        runCatching { cm(c).unregisterNetworkCallback(cb) }
    }

    /**
     * A VPN such as Tailscale is on: Android then lets an app use only the VPN, so Phone Bridge can't
     * reach the group even after joining it (netd: "can't select networks other than <vpn>").
     */
    fun vpnOn(c: Context) = cm(c).let { m -> m.getNetworkCapabilities(m.activeNetwork)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true }

    private fun gateway(lp: LinkProperties) =
        lp.routes.firstOrNull { it.hasGateway() && it.gateway is Inet4Address }?.gateway?.hostAddress

    private fun cm(c: Context) = c.getSystemService(ConnectivityManager::class.java)
}
