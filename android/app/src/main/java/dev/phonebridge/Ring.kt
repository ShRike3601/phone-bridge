package dev.phonebridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaPlayer
import android.media.RingtoneManager
import android.os.Handler
import android.os.Looper

/**
 * Find my phone: the laptop sends `ring` on /events. Plays the alarm sound at full alarm volume
 * (the alarm stream ignores silent and vibrate mode) for up to a minute, until Stop is tapped.
 */
object Ring {
    private const val ID = 6
    private val main = Handler(Looper.getMainLooper())
    private var player: MediaPlayer? = null
    private var oldVolume = -1

    fun start(c: Context) = main.post {
        if (player != null) return@post
        val am = c.getSystemService(AudioManager::class.java)
        oldVolume = am.getStreamVolume(AudioManager.STREAM_ALARM)
        am.setStreamVolume(AudioManager.STREAM_ALARM, am.getStreamMaxVolume(AudioManager.STREAM_ALARM), 0)
        val sound = RingtoneManager.getDefaultUri(RingtoneManager.TYPE_ALARM) ?: RingtoneManager.getDefaultUri(RingtoneManager.TYPE_RINGTONE)
        player = runCatching {
            MediaPlayer().apply {
                setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ALARM).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
                setDataSource(c, sound); isLooping = true; prepare(); start()
            }
        }.getOrNull()
        val nm = c.getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel("ring", "Find my phone", NotificationManager.IMPORTANCE_HIGH).apply { setSound(null, null) })
        val stop = PendingIntent.getBroadcast(c, 6, Intent(c, Stop::class.java), PendingIntent.FLAG_IMMUTABLE)
        nm.notify(ID, Notification.Builder(c, "ring").setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Your laptop is looking for this phone")
            .setContentText("Tap to stop ringing")
            .setContentIntent(stop).setDeleteIntent(stop).setAutoCancel(true)
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .setCategory(Notification.CATEGORY_ALARM).build())
        main.postDelayed({ stop(c) }, 60_000)
    }

    fun stop(c: Context) = main.post {
        main.removeCallbacksAndMessages(null)
        player?.runCatching { stop(); release() }
        player = null
        if (oldVolume >= 0) c.getSystemService(AudioManager::class.java).setStreamVolume(AudioManager.STREAM_ALARM, oldVolume, 0)
        oldVolume = -1
        c.getSystemService(NotificationManager::class.java).cancel(ID)
    }

    class Stop : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) { stop(c.applicationContext) }
    }
}
