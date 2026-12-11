package dev.phonebridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.util.Base64
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

/**
 * App updates from the laptop (`phone-bridge publish-app`): when the laptop's copy of the app differs
 * from the installed one, shows an "Update available" notification; [UpdateActivity] installs it.
 * The APK's SHA-256 is its version.
 */
object Updater {
    private const val ID = 5

    /** SHA-256 (base64url) of the installed APK, cached until the app is updated again. */
    fun own(c: Context): String {
        val p = c.getSharedPreferences("pb", Context.MODE_PRIVATE)
        val stamp = c.packageManager.getPackageInfo(c.packageName, 0).lastUpdateTime.toString()
        p.getString("apk_sha", null)?.split(' ')?.takeIf { it[0] == stamp }?.let { return it[1] }
        val sha = sha256(File(c.applicationInfo.sourceDir).inputStream().use { i ->
            MessageDigest.getInstance("SHA-256").also { d -> val b = ByteArray(256 * 1024); while (true) { val n = i.read(b); if (n < 0) break; d.update(b, 0, n) } }
        })
        p.edit().putString("apk_sha", "$stamp $sha").apply()
        return sha
    }

    fun sha256(d: MessageDigest): String = Base64.encodeToString(d.digest(), Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP)

    /** Asks the laptop which app it offers; quiet when it offers none (404) or the same one. */
    fun check(c: Context, api: Api, host: String) {
        val nm = c.getSystemService(NotificationManager::class.java)
        val v = runCatching { JSONObject(api.get(host, "/app/version")) }.getOrNull() ?: return
        if (v.getString("sha256") == own(c)) { nm.cancel(ID); return }
        nm.createNotificationChannel(NotificationChannel("update", "App updates", NotificationManager.IMPORTANCE_DEFAULT))
        val open = PendingIntent.getActivity(c, 3, Intent(c, UpdateActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        nm.notify(ID, Notification.Builder(c, "update").setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Phone Bridge Link update available")
            .setContentText("Your PC has a newer version. Tap to install.")
            .setContentIntent(open).setAutoCancel(true).build())
    }

    fun dismiss(c: Context) = c.getSystemService(NotificationManager::class.java).cancel(ID)
}
