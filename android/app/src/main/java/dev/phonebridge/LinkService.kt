package dev.phonebridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.provider.MediaStore
import java.io.IOException

/**
 * The always-on link to the laptop while the bridge is on: an ongoing notification says whether the
 * laptop is connected (and over what), with a Disconnect button that turns the bridge off from
 * anywhere. While connected it holds `GET /events` open and saves files the laptop sends
 * ("Send to my phone") into Downloads/Phone Bridge.
 */
class LinkService : Service() {
    @Volatile private var running = false
    @Volatile private var conn: java.net.HttpURLConnection? = null
    @Volatile private var lastText = "Looking for your PC…"
    @Volatile private var lastConnected = false

    override fun onBind(i: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        getSystemService(NotificationManager::class.java).apply {
            createNotificationChannel(NotificationChannel("link", "PC connection", NotificationManager.IMPORTANCE_LOW))
            createNotificationChannel(NotificationChannel("received", "Files from PC", NotificationManager.IMPORTANCE_DEFAULT))
        }
    }

    override fun onStartCommand(i: Intent?, flags: Int, startId: Int): Int {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        if (i?.action == "off") {
            prefs.edit().putBoolean("on", false).apply()
            lastConnected = false; lastText = "Looking for your PC…"
            if (ScreenService.active) startService(Intent(this, ScreenService::class.java).setAction("stop"))
            if (prefs.getBoolean("wd_req", false)) {
                Thread {
                    val api = Api(prefs.getString("fp", "") ?: "", Vault.get(prefs), prefs.getInt("port", 0))
                    Links.candidates(prefs).firstOrNull {
                        runCatching { api.conn(it, "/wifidirect/stop", "POST", "", timeout = 1500).disconnect() }.isSuccess
                    }?.let { prefs.edit().putBoolean("wd_req", false).apply() }
                }.start()
            }
            stopSelf()
            nm().notify(OFF_ID, offNotice())
            return START_NOT_STICKY
        }
        if (!prefs.getBoolean("on", true) || prefs.getString("fp", "").isNullOrEmpty()) { stopSelf(); return START_NOT_STICKY }
        nm().cancel(OFF_ID)
        startForeground(ID, notice(lastText, lastConnected), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        if (android.os.Build.VERSION.SDK_INT >= 31) Links.directFirst = getSystemService(android.net.wifi.WifiManager::class.java).isStaConcurrencyForLocalOnlyConnectionsSupported
        if (!running) {
            running = true
            worker = Thread { loop(prefs) }.apply { start() }
            prefs.registerOnSharedPreferenceChangeListener(modeChanged)
        } else if (i?.action == "retry") {
            WifiDirect.resetCooldown()
            Thread { worker?.interrupt() }.start()
        }
        return START_STICKY
    }

    @Volatile private var worker: Thread? = null

    /** The user picked another link (Settings): drop the current one and look again under the new mode. */
    private val modeChanged = android.content.SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == "link") Thread { conn?.disconnect(); worker?.interrupt() }.start() // off the main thread: disconnect may block
    }

    override fun onDestroy() {
        running = false
        lastConnected = false; lastText = "Looking for your PC…"
        Tailscale.home(this)
        getSharedPreferences("pb", MODE_PRIVATE).unregisterOnSharedPreferenceChangeListener(modeChanged)
        WifiDirect.release(this)
        conn?.disconnect()
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    private fun loop(prefs: android.content.SharedPreferences) {
        var wait = 5_000L
        while (running) {
            val api = Api(prefs.getString("fp", "")!!, Vault.get(prefs), prefs.getInt("port", 0))
            // Candidates come best first, so Wi-Fi Direct is joined only when the cable and home Wi-Fi didn't answer.
            // With a VPN (Tailscale) on, Android won't let us use the group, so auto mode skips it.
            val vpn = WifiDirect.vpnOn(this)
            val host = Links.candidates(prefs).firstOrNull {
                running && Links.answers(this, prefs, api, it, if (Links.mode(prefs) == "auto") 12_000 else 30_000)
            }
            if (host != WifiDirect.host && (host != null || Links.mode(prefs) != "wifidirect")) WifiDirect.release(this)
            if (host == null) {
                val away = Tailscale.away(this, prefs)
                say(when {
                    away != null -> away
                    Links.mode(prefs) != "wifidirect" -> "PC not reachable · trying again"
                    !WifiDirect.isWifiEnabled(this) -> "Wi-Fi is off · turn Wi-Fi on to use Wi-Fi Direct"
                    vpn -> "Tailscale is on: it blocks Wi-Fi Direct · turn Tailscale off, or use Automatic"
                    else -> "Looking for Wi-Fi Direct (${WifiDirect.ssid(prefs) ?: "not paired"})"
                }, false)
                try { Thread.sleep(wait) } catch (e: InterruptedException) { wait = 5_000L; continue } // link mode changed: look now
                wait = minOf(wait * 2, 60_000) // far from home: try less often to save battery
                continue
            }
            wait = 5_000L
            if (Links.rank(host) < 3) Tailscale.home(this) // home again: Tailscale isn't needed
            connected(host)
            runCatching { Links.learn(prefs, org.json.JSONArray(api.get(host, "/addrs")).let { a -> List(a.length()) { a.getString(it) } }) }
            runCatching {
                val wd = org.json.JSONObject(api.get(host, "/wifidirect"))
                WifiDirect.save(prefs, wd.optString("ssid"), wd.optString("pass"), wd.optString("bssid").ifBlank { null })
            }
            if (host != WifiDirect.host && Links.mode(prefs) != "wifidirect" && prefs.getBoolean("wd_req", false)) {
                runCatching { api.post(host, "/wifidirect/stop", ""); prefs.edit().putBoolean("wd_req", false).apply() }
            }
            DeviceStatus.push(this, api, host)
            try { listen(api, host) } catch (e: Exception) { android.util.Log.w("pb", "link dropped: $e") } // look again
        }
    }

    /** One event per line: `file <id>\t<name>\t<size>`, `ring`, or `ping` (keep-alive, every 20 s). */
    private fun listen(api: Api, host: String) {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        var hits = 0
        val c = api.conn(host, "/events", read = 45_000).also { conn = it }
        try {
            c.inputStream.bufferedReader().forEachLine { l ->
                if (!running) throw IOException("stopped")
                // Every keep-alive (20 s): if a better link answers twice in a row (home again, cable in), reconnect over it.
                if (l == "ping") {
                    if (!lastConnected) connected(host)
                    DeviceStatus.push(this, api, host)
                    hits = if (Links.better(prefs, host).any { Links.answers(this, prefs, api, it) }) hits + 1 else 0
                    if (hits >= Links.UPGRADE_AFTER) throw IOException("better link")
                }
                if (l == "ring") Ring.start(applicationContext)
                if (l.startsWith("pfs ")) PhoneShare.handleCommand(applicationContext, api, host, l)
                if (l == "cam start") runCatching { CamService.start(applicationContext) }
                if (l == "cam stop") runCatching { CamService.stop(applicationContext) }
                if (l == "cam flip") runCatching { CamService.command(applicationContext, "flip") }
                if (l == "cam torch") runCatching { CamService.command(applicationContext, "torch") }
                if (l == "mic start") runCatching { MicService.start(applicationContext) }
                if (l == "mic stop") runCatching { MicService.stop(applicationContext) }
                if (l.startsWith("file ")) {
                    val (id, name, _) = l.removePrefix("file ").split('\t')
                    try { receive(api, host, id, name) } catch (e: IOException) {
                        if (e.message?.contains("HTTP 404") != true) throw e // 404: gone from the laptop, skip it
                    }
                }
            }
        } finally { c.disconnect() }
    }

    private fun receive(api: Api, host: String, id: String, name: String) {
        // The name comes from the laptop: keep plain path segments only, so nothing lands outside our folder.
        val parts = name.split('/').map { it.replace(Regex("[\\\\:*?\"<>|\\p{Cntrl}]"), "_").trim() }.filter { it.isNotEmpty() && it != "." && it != ".." }
        if (parts.isEmpty()) return
        val rel = (listOf("Download", "Phone Bridge") + parts.dropLast(1)).joinToString("/")
        say("Receiving ${parts.last()}", true)
        val c = api.conn(host, "/outbox?id=" + enc(id), timeout = 10_000, read = 60_000)
        val v = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, parts.last())
            put(MediaStore.Downloads.MIME_TYPE, c.contentType?.substringBefore(';')?.trim() ?: "application/octet-stream")
            put(MediaStore.Downloads.RELATIVE_PATH, rel)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val u = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, v) ?: throw IOException("Cannot write to Downloads")
        try {
            c.inputStream.use { i -> contentResolver.openOutputStream(u)!!.use { i.copyTo(it, 256 * 1024) } }
        } catch (e: Exception) {
            contentResolver.delete(u, null, null) // no half file; the laptop keeps offering it
            throw e
        } finally { c.disconnect() }
        contentResolver.update(u, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        api.post(host, "/outbox/done?id=" + enc(id), "")
        nm().notify(RECEIVED_ID, Notification.Builder(this, "received").setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Received from PC").setContentText("${parts.joinToString("/")} → $rel").setAutoCancel(true).build())
        connected(host)
    }

    private fun connected(host: String) = say("Connected · " + Links.name(host) + " · encrypted (TLS 1.3)", true)

    private fun nm(): NotificationManager = getSystemService(NotificationManager::class.java)

    private fun say(text: String, connected: Boolean) {
        lastText = text
        lastConnected = connected
        if (running) nm().notify(ID, notice(text, connected))
    }

    private fun notice(text: String, connected: Boolean): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val off = PendingIntent.getService(this, 1, Intent(this, LinkService::class.java).setAction("off"), PendingIntent.FLAG_IMMUTABLE)
        val retry = PendingIntent.getService(this, 5, Intent(this, LinkService::class.java).setAction("retry"), PendingIntent.FLAG_IMMUTABLE)
        nm()
        val b = Notification.Builder(this, "link")
            .setSmallIcon(R.drawable.ic_fg)
            .setContentTitle(if (connected) "PC connected" else "PC not connected")
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
        if (connected) {
            b.addAction(Notification.Action.Builder(null, "Disconnect", off).build())
        } else {
            b.addAction(Notification.Action.Builder(null, "Retry", retry).build())
            b.addAction(Notification.Action.Builder(null, "Turn off", off).build())
        }
        return b.build()
    }

    private fun offNotice(): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val on = PendingIntent.getBroadcast(this, 2, Intent(this, Reconnect::class.java), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, "link")
            .setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Bridge is off")
            .setContentText("No network activity. Tap Turn on to look for your PC.")
            .setContentIntent(open)
            .addAction(Notification.Action.Builder(null, "Turn on", on).build())
            .build()
    }

    /** "Reconnect" button, phone start-up and app update: turn the bridge back on. */
    class Reconnect : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) {
            val p = c.getSharedPreferences("pb", MODE_PRIVATE)
            if (i.action != null && !p.getBoolean("on", true)) return // phone start-up or app update: stays off if it was off
            p.edit().putBoolean("on", true).apply()
            start(c)
        }
    }

    companion object {
        private const val ID = 2
        private const val OFF_ID = 3
        private const val RECEIVED_ID = 4
        fun start(c: Context) = c.startForegroundService(Intent(c, LinkService::class.java))
        fun stop(c: Context) = c.stopService(Intent(c, LinkService::class.java))
    }
}
