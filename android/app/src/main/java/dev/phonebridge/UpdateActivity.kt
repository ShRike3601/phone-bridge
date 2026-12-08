package dev.phonebridge

import android.app.Activity
import android.app.PendingIntent
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import org.json.JSONObject
import java.security.MessageDigest

/**
 * Downloads the app the laptop offers ([Updater]) and hands it to Android's installer, which asks the
 * user to confirm. The download is checked against the SHA-256 the laptop announced; Android itself
 * refuses an APK signed with another key.
 */
class UpdateActivity : Activity() {
    private lateinit var msg: TextView
    private lateinit var btn: Button
    @Volatile private var busy = false

    override fun onCreate(s: Bundle?) {
        super.onCreate(s)
        val pad = (24 * resources.displayMetrics.density).toInt()
        msg = TextView(this).apply { textSize = 18f }
        btn = Button(this).apply { visibility = android.view.View.GONE }
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL; gravity = Gravity.CENTER; setPadding(pad, pad, pad, pad)
            addView(msg); addView(btn)
        })
        title = "Update Phone Bridge"
        if (intent?.action == "status") { busy = true; onNewIntent(intent) } // installer answered after this screen was closed
    }

    override fun onResume() {
        super.onResume()
        if (busy) return
        if (!packageManager.canRequestPackageInstalls()) {
            show("Allow Phone Bridge to install its updates (one time), then come back.", "Open settings") {
                startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
            }
            return
        }
        busy = true
        show("Downloading the update from your laptop…")
        Thread { runCatching { install() }.onFailure { e -> runOnUiThread { busy = false; show("Update failed: ${e.message}", "Try again") { onResume() } } } }.start()
    }

    private fun install() {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        val api = Api(prefs.getString("fp", "")!!, Vault.get(prefs), prefs.getInt("port", 0))
        val host = Links.candidates(prefs).firstOrNull { api.ping(it) } ?: error("laptop not reachable")
        val v = JSONObject(api.get(host, "/app/version"))
        val want = v.getString("sha256")
        if (want == Updater.own(this)) { runOnUiThread { Updater.dismiss(this); show("Phone Bridge is up to date.") }; busy = false; return }
        val pi = packageManager.packageInstaller
        val id = pi.createSession(PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL))
        pi.openSession(id).use { s ->
            val d = MessageDigest.getInstance("SHA-256")
            val c = api.conn(host, "/app.apk", timeout = 10_000, read = 60_000)
            try {
                c.inputStream.use { i ->
                    s.openWrite("app.apk", 0, v.getLong("size")).use { o ->
                        val b = ByteArray(256 * 1024)
                        while (true) { val n = i.read(b); if (n < 0) break; d.update(b, 0, n); o.write(b, 0, n) }
                        s.fsync(o)
                    }
                }
            } finally { c.disconnect() }
            if (Updater.sha256(d) != want) { s.abandon(); error("download damaged, try again") }
            val back = Intent(this, UpdateActivity::class.java).setAction("status")
            s.commit(PendingIntent.getActivity(this, 4, back, PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT).intentSender)
        }
        runOnUiThread { show("Installing…") }
    }

    /** Installer status comes back here (launchMode singleTop). */
    override fun onNewIntent(i: Intent) {
        super.onNewIntent(i)
        if (i.action != "status") return
        when (val st = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> @Suppress("DEPRECATION") (i.getParcelableExtra<Intent>(Intent.EXTRA_INTENT))?.let { startActivity(it) }
            PackageInstaller.STATUS_SUCCESS -> { Updater.dismiss(this); show("Updated.") }
            else -> { busy = false; show("Update not installed (${i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE) ?: st}).", "Try again") { onResume() } }
        }
    }

    private fun show(text: String, button: String? = null, onClick: (() -> Unit)? = null) {
        msg.text = text
        btn.visibility = if (button == null) android.view.View.GONE else android.view.View.VISIBLE
        btn.text = button ?: ""
        btn.setOnClickListener { onClick?.invoke() }
    }
}
