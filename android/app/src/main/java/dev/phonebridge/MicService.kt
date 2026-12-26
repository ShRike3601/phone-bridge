package dev.phonebridge

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.IBinder
import java.net.HttpURLConnection

/**
 * Streams 16 kHz mono 16-bit PCM microphone audio over TLS 1.3 (`POST /mic`) to the paired PC
 * for live output (e.g. VB-Cable virtual mic) or direct WAV recording.
 */
class MicService : Service() {
    @Volatile private var running = false
    @Volatile private var conn: HttpURLConnection? = null
    private var recorder: AudioRecord? = null

    override fun onBind(i: Intent?): IBinder? = null

    override fun onStartCommand(i: Intent?, flags: Int, startId: Int): Int {
        if (i?.action == "stop") {
            running = false
            notifyState(false)
            Thread { runCatching { conn?.disconnect() } }.start()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }
        if (checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            notifyState(false); stopSelf(); return START_NOT_STICKY
        }
        notifyState(true)
        startForeground(ID, notice(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
        if (!running) {
            running = true
            Thread { stream() }.start()
        }
        return START_NOT_STICKY
    }

    @SuppressLint("MissingPermission")
    private fun stream() {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        val fp = prefs.getString("fp", "") ?: ""
        val port = prefs.getInt("port", 0)
        if (fp.isEmpty() || port == 0) { stopSelf(); return }
        val api = Api(fp, Vault.get(prefs), port)
        val host = Links.candidates(prefs).firstOrNull { Links.answers(this, prefs, api, it, 6000) }
        if (host == null) { stopSelf(); return }

        val rate = 16000
        val minBuf = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val bufSize = maxOf(minBuf * 2, 4096)
        val ar = runCatching {
            AudioRecord(MediaRecorder.AudioSource.MIC, rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, bufSize)
        }.getOrNull() ?: run { stopSelf(); return }
        recorder = ar
        if (ar.state != AudioRecord.STATE_INITIALIZED) { ar.release(); stopSelf(); return }

        try {
            val c = api.upload(host, "/mic?rate=$rate").also { conn = it }
            c.setRequestProperty("Content-Type", "application/octet-stream")
            val out = c.outputStream
            val buf = ByteArray(1024)
            ar.startRecording()
            while (running) {
                val n = ar.read(buf, 0, buf.size)
                if (n > 0) {
                    out.write(buf, 0, n)
                    out.flush()
                }
            }
            runCatching { out.close(); c.responseCode }
        } catch (_: Exception) {
        } finally {
            runCatching { ar.stop() }
            runCatching { ar.release() }
            recorder = null
            conn?.disconnect()
            stopSelf()
        }
    }

    override fun onDestroy() {
        running = false
        notifyState(false)
        runCatching { recorder?.stop() }
        Thread { runCatching { conn?.disconnect() } }.start()
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    private fun notice(): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel("media", "Camera & Mic", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 13, Intent(this, MicService::class.java).setAction("stop"), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, "media")
            .setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Phone microphone active")
            .setContentText("Streaming audio to PC · TLS 1.3")
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .build()
    }

    companion object {
        private const val ID = 7
        @Volatile var active = false
        @Volatile var onStateChanged: (() -> Unit)? = null
        private fun notifyState(v: Boolean) {
            if (active != v) {
                active = v
                android.os.Handler(android.os.Looper.getMainLooper()).post { onStateChanged?.invoke() }
            }
        }
        fun start(c: Context) = c.startForegroundService(Intent(c, MicService::class.java))
        fun stop(c: Context) {
            notifyState(false)
            runCatching { c.stopService(Intent(c, MicService::class.java)) }
        }
    }
}
