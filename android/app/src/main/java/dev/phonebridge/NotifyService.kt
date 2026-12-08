package dev.phonebridge

import android.app.Notification
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.service.notification.NotificationListenerService
import android.service.notification.StatusBarNotification
import org.json.JSONObject
import java.util.concurrent.Executors

/**
 * Mirrors phone notifications to the laptop as Windows toasts, and carries out Reply/Dismiss from
 * the toast (via `GET /events`) with the notification's own reply action. Android only runs this
 * after the user switches it on in Settings › Notification access, and it sends nothing while the
 * bridge is off. Content and replies stay in memory only and are never logged.
 */
class NotifyService : NotificationListenerService() {
    private val io = Executors.newSingleThreadExecutor()

    override fun onListenerConnected() { live = this }
    override fun onListenerDisconnected() { if (live === this) live = null }
    override fun onDestroy() { if (live === this) live = null; super.onDestroy() }

    override fun onNotificationPosted(sbn: StatusBarNotification) {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        if (!prefs.getBoolean("on", true) || !prefs.getBoolean("mirror", false)) return
        if (sbn.packageName == packageName || sbn.isOngoing) return // skip our own and progress/music notices
        val n = sbn.notification
        if (n.flags and Notification.FLAG_GROUP_SUMMARY != 0) return
        if (n.visibility == Notification.VISIBILITY_SECRET) return // the app asked never to show it off the lock screen: not on a laptop either
        val title = n.extras.getCharSequence(Notification.EXTRA_TITLE)?.toString() ?: ""
        val text = n.extras.getCharSequence(Notification.EXTRA_TEXT)?.toString() ?: ""
        if (title.isEmpty() && text.isEmpty()) return
        val app = runCatching { packageManager.getApplicationLabel(packageManager.getApplicationInfo(sbn.packageName, 0)).toString() }
            .getOrDefault(sbn.packageName)
        synchronized(recent) { recent[sbn.key] = n }
        val body = JSONObject().put("app", app).put("title", title).put("text", text)
            .put("key", sbn.key).put("canReply", replyAction(n) != null).toString()
        send("/notify", body)
    }

    override fun onNotificationRemoved(sbn: StatusBarNotification) {
        if (synchronized(recent) { recent.remove(sbn.key) } != null) send("/notify/removed", JSONObject().put("key", sbn.key).toString())
    }

    private fun send(path: String, body: String) {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        if (!prefs.getBoolean("on", true) || !prefs.getBoolean("mirror", false)) return
        io.execute {
            runCatching {
                val token = Vault.get(prefs) ?: return@runCatching
                val api = Api(prefs.getString("fp", "")!!, token, prefs.getInt("port", 0))
                // Background: only known addresses, no network scan.
                for (h in prefs.getString("hosts", "")!!.split(',').filter { it.isNotEmpty() }) {
                    if (runCatching { api.post(h, path, body) }.isSuccess) break
                }
            }
        }
    }

    companion object {
        @Volatile private var live: NotifyService? = null
        // Recent mirrored notifications by key, so a reply from the laptop can use their reply action.
        private val recent = object : LinkedHashMap<String, Notification>() {
            override fun removeEldestEntry(e: MutableMap.MutableEntry<String, Notification>) = size > 50
        }

        private fun replyAction(n: Notification): Notification.Action? =
            n.actions?.filter { a -> a.remoteInputs?.any { it.allowFreeFormInput } == true }
                ?.let { l -> l.firstOrNull { it.semanticAction == Notification.Action.SEMANTIC_ACTION_REPLY } ?: l.firstOrNull() }

        /** `reply <key>\t<text>` from the laptop: answers through the app's own reply action. */
        fun reply(c: Context, key: String, text: String) {
            val prefs = c.getSharedPreferences("pb", Context.MODE_PRIVATE)
            if (!prefs.getBoolean("mirror", false)) return // replies only while mirroring is on
            val a = replyAction(synchronized(recent) { recent[key] } ?: return) ?: return
            val results = Bundle()
            a.remoteInputs.filter { it.allowFreeFormInput }.forEach { results.putCharSequence(it.resultKey, text) }
            val fill = Intent()
            RemoteInput.addResultsToIntent(a.remoteInputs, fill, results)
            runCatching { a.actionIntent.send(c, 0, fill) }
        }

        /** `dismiss <key>` from the laptop. */
        fun dismiss(key: String) { runCatching { live?.cancelNotification(key) } }

        /** Undoes the laptop's line escaping (`\\` `\n` `\r` `\t`). */
        fun unescape(s: String): String {
            val o = StringBuilder(s.length)
            var i = 0
            while (i < s.length) {
                val c = s[i++]
                if (c != '\\' || i == s.length) { o.append(c); continue }
                o.append(when (val e = s[i++]) { 'n' -> '\n'; 'r' -> '\r'; 't' -> '\t'; else -> e })
            }
            return o.toString()
        }
    }
}
