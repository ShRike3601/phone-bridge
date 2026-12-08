package dev.phonebridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent

/**
 * Tailscale only while away: when the laptop answers on no home link (cable, Wi-Fi, Wi-Fi Direct),
 * Phone Bridge asks the Tailscale app to connect (its public automation broadcast), and to disconnect
 * again once a home link answers or the bridge is turned off. It only turns off what it turned on.
 * If the broadcast doesn't take, a notification offers one tap to do it. The laptop does the same on
 * its side (laptop/src/tailscale.rs). Off with Settings › "Tailscale only when away".
 */
object Tailscale {
    private const val PKG = "com.tailscale.ipn"
    private const val CONNECT = "com.tailscale.ipn.CONNECT_VPN"
    private const val DISCONNECT = "com.tailscale.ipn.DISCONNECT_VPN"
    private const val ID = 7
    /** Tailscale on but still no laptop after this long (laptop off?): turn it off and rest. */
    private const val GIVE_UP_MS = 10 * 60_000L
    private const val REST_MS = 30 * 60_000L

    fun installed(c: Context) = runCatching { c.packageManager.getPackageInfo(PKG, 0) }.isSuccess
    fun auto(c: Context) = prefs(c).getBoolean("ts_auto", true)

    private fun prefs(c: Context) = c.getSharedPreferences("pb", Context.MODE_PRIVATE)
    private fun mine(c: Context) = prefs(c).getBoolean("ts_mine", false)

    private var since = 0L     // when we asked Tailscale to connect
    private var restUntil = 0L // gave up: don't ask again before this
    private var prompted = false

    /** No home link answered (again). Returns a status line, or null when Tailscale isn't ours to start. */
    fun away(c: Context, p: android.content.SharedPreferences): String? {
        if (!auto(c) || Links.mode(p) != "auto" || !installed(c) || Links.candidates(p).none { Links.isInternet(it) }) return null
        val now = System.currentTimeMillis()
        if (now < restUntil) return null
        val vpn = WifiDirect.vpnOn(c)
        if (!mine(c) && vpn) return null // the user runs Tailscale (or another VPN) themselves
        if (!mine(c)) {
            send(c, CONNECT)
            prefs(c).edit().putBoolean("ts_mine", true).apply()
            since = now; prompted = false
            return "Away from your laptop · turning on Tailscale"
        }
        if (!vpn && now - since > 20_000 && !prompted) { prompt(c); prompted = true } // Android held the broadcast back
        if (now - since > GIVE_UP_MS) { home(c); restUntil = now + REST_MS; return null }
        return if (vpn) "Away from your laptop · trying over Tailscale" else "Tap the notification to turn on Tailscale"
    }

    /** A home link answers, or the bridge is off: turn off what we turned on. */
    fun home(c: Context) {
        c.getSystemService(NotificationManager::class.java).cancel(ID)
        if (!mine(c)) return
        send(c, DISCONNECT)
        prefs(c).edit().putBoolean("ts_mine", false).apply()
    }

    private fun send(c: Context, action: String) =
        runCatching { c.sendBroadcast(Intent(action).setClassName(PKG, "$PKG.IPNReceiver")) }

    /** One tap: Tailscale's own automation screen connects (an app may start activities from a tapped notification). */
    private fun prompt(c: Context) {
        val i = Intent(CONNECT).setPackage(PKG).takeIf { c.packageManager.resolveActivity(it, 0) != null }
            ?: c.packageManager.getLaunchIntentForPackage(PKG) ?: return
        val nm = c.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel("away", "Away from the laptop", NotificationManager.IMPORTANCE_DEFAULT))
        nm.notify(ID, Notification.Builder(c, "away").setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Away from your laptop")
            .setContentText("Tap to turn on Tailscale and reach it from here")
            .setContentIntent(PendingIntent.getActivity(c, 7, i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK), PendingIntent.FLAG_IMMUTABLE))
            .setAutoCancel(true).build())
    }
}
