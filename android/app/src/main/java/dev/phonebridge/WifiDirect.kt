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
    @Volatile private var ipReady = false
    private var callback: ConnectivityManager.NetworkCallback? = null
    private var waiters = 0
    @Volatile private var failedAt = 0L
    /** Auto mode: after a failed join (laptop not in range), don't ask Android again for this long. */
    private const val RETRY_MS = 15 * 60_000L

    fun resetCooldown() { failedAt = 0L }

    fun configured(p: SharedPreferences) = p.contains("wd_ssid")
    fun ssid(p: SharedPreferences): String? = p.getString("wd_ssid", null)

    /** WPA2 limits: SSID 1–32 bytes, passphrase 8–63 printable ASCII characters. */
    fun valid(ssid: String?, pass: String?) =
        ssid != null && pass != null && ssid.toByteArray().size in 1..32 && pass.length in 8..63 && pass.all { it in ' '..'~' }

    /** From the pairing link's `w` (SSID) and `k` (passphrase). A laptop without them clears the old ones. */
    fun fromPairing(p: SharedPreferences, u: Uri) {
        if (!save(p, u.getQueryParameter("w"), u.getQueryParameter("k"))) {
            p.edit().remove("wd_ssid").remove("wd_pass_enc").apply()
        }
    }

    fun save(p: SharedPreferences, ssid: String?, pass: String?): Boolean {
        if (!valid(ssid, pass)) return false
        p.edit().putString("wd_ssid", ssid).apply()
        Vault.putSecret(p, "wd_pass", pass!!)
        return true
    }

    /**
     * The joined group, joining first if needed (blocks up to [waitMs]; may show Android's one-time
     * approval dialog). Pinned "wifidirect" mode keeps the request open so Android joins whenever the
     * laptop comes in range; auto mode gives up after [waitMs] and waits [RETRY_MS] before asking again.
     */
    fun join(c: Context, p: SharedPreferences, waitMs: Long = 30_000): Network? {
        network?.let { return it }
        if (!configured(p)) return null
        val cbRef: ConnectivityManager.NetworkCallback
        synchronized(this) {
            if (callback == null) {
                if (System.currentTimeMillis() - failedAt < RETRY_MS) return null
                val pass = Vault.getSecret(p, "wd_pass") ?: return null
                val spec = WifiNetworkSpecifier.Builder().setSsid(p.getString("wd_ssid", "")!!).setWpa2Passphrase(pass).build()
                val req = NetworkRequest.Builder()
                    .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
                    .removeCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) // the group has no internet: that's fine
                    .setNetworkSpecifier(spec)
                    .build()
                val cb = object : ConnectivityManager.NetworkCallback() {
                    override fun onAvailable(n: Network) {
                        android.util.Log.i("pb", "WifiDirect onAvailable")
                        network = n
                    }
                    override fun onLinkPropertiesChanged(n: Network, lp: LinkProperties) {
                        gateway(lp)?.let { host = it }
                        val hasIp4 = lp.linkAddresses.any { it.address is Inet4Address && !it.address.isLoopbackAddress }
                        if (hasIp4) {
                            ipReady = true
                            android.util.Log.i("pb", "WifiDirect IPv4 ready; host=$host")
                        }
                    }
                    // Android doesn't rejoin a lost specifier network (laptop restarted, out of range): drop the
                    // request so the next join() asks again (silent once approved).
                    override fun onLost(n: Network) {
                        android.util.Log.w("pb", "WifiDirect onLost")
                        if (network == n) { network = null; ipReady = false; c.mainExecutor.execute { release(c) } }
                    }
                    override fun onUnavailable() {
                        android.util.Log.w("pb", "WifiDirect onUnavailable")
                        synchronized(this@WifiDirect) { if (callback == this) callback = null }
                        failedAt = System.currentTimeMillis()
                    }
                }
                ipReady = false
                callback = cb
                cm(c).requestNetwork(req, cb)
            }
            cbRef = callback!!
            waiters++
        }
        try {
            val end = System.currentTimeMillis() + waitMs
            while (network == null && callback === cbRef && System.currentTimeMillis() < end) {
                try { Thread.sleep(250) } catch (e: InterruptedException) { Thread.currentThread().interrupt(); break } // caller wants to stop
            }
            // Wait briefly for DHCP to finish assigning an IPv4 address after L2 association before pinging.
            val dhcpEnd = minOf(end, System.currentTimeMillis() + 2500)
            while (network != null && !ipReady && callback === cbRef && System.currentTimeMillis() < dhcpEnd) {
                try { Thread.sleep(150) } catch (e: InterruptedException) { Thread.currentThread().interrupt(); break }
            }
        } finally {
            var drop = false
            synchronized(this) {
                waiters--
                if (network == null && waiters == 0 && callback === cbRef) {
                    failedAt = System.currentTimeMillis()
                    drop = true
                }
            }
            if (drop) release(c)
        }
        return network
    }

    /** Leave the group (a better link answered, the mode changed, or the bridge is off). */
    fun release(c: Context) {
        val cb = synchronized(this) { callback.also { callback = null } } ?: return
        network = null
        ipReady = false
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
