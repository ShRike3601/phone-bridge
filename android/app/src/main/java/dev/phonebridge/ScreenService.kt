package dev.phonebridge

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.Bitmap
import android.graphics.PixelFormat
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.view.Surface
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import kotlin.math.max
import kotlin.math.min

/**
 * Streams the phone screen to the laptop over the pinned TLS connection: H.264 from the phone's
 * video encoder, or JPEG frames if no encoder is usable. Runs only after Android's own consent
 * prompt, always with a visible notification and a Stop button.
 *
 * Follows the link policy in [Links]: quality is picked per link (full resolution on the USB cable),
 * and the stream moves to a better link when one appears, or to the next one when the current drops.
 * On Wi-Fi Direct the upload and the control stream are bound to that network by [Api].
 */
class ScreenService : Service() {
    companion object {
        @Volatile var active = false
    }

    /**
     * Per-link quality. The cable has bandwidth to spare: full size at up to 120 fps (frames still come
     * only as fast as the phone's screen refreshes). Wi-Fi gets a size it can carry smoothly.
     */
    private data class Quality(val maxSide: Int, val fps: Int, val bitrate: Int)
    private fun quality(host: String) =
        when (Links.rank(host)) {
            0 -> Quality(2560, 120, 24_000_000)
            // Wi-Fi Direct is one radio hop (no router), but the laptop's radio also serves the home
            // network, possibly on another channel: same budget as Wi-Fi rather than more.
            1, 2 -> Quality(1600, 60, 8_000_000)
            else -> Quality(1280, 30, 3_000_000) // internet: home upload speed is the limit
        }

    @Volatile private var running = false
    @Volatile private var relink = false // set when a better link appears: the stream ends and restarts there
    @Volatile private var turned = false // the phone rotated: the stream restarts at the new shape, same link
    private var rotation: DisplayManager.DisplayListener? = null
    private var projection: MediaProjection? = null
    private var display: VirtualDisplay? = null
    private var reader: ImageReader? = null

    override fun onBind(i: Intent?): IBinder? = null

    @Suppress("DEPRECATION")
    override fun onStartCommand(i: Intent?, flags: Int, startId: Int): Int {
        if (i == null || i.action == "stop" || running) {
            if (i?.action == "stop" || i == null) stopSelf()
            return START_NOT_STICKY
        }
        startForeground(1, notice("Encrypted with TLS 1.3. Tap Stop to end."), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)

        val proj = getSystemService(MediaProjectionManager::class.java)
            .getMediaProjection(i.getIntExtra("code", 0), i.getParcelableExtra("data")!!)
        projection = proj
        proj.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() { stopSelf() } // user revoked it from the system UI
        }, Handler(Looper.getMainLooper()))

        val api = Api(i.getStringExtra("fp")!!, i.getStringExtra("token"), i.getIntExtra("port", 0))
        val first = i.getStringExtra("host")!!
        running = true
        active = true
        Thread {
            try { run(api, proj, first) } catch (e: Exception) { /* share stopped */ }
            Handler(Looper.getMainLooper()).post { stopSelf() }
        }.start()
        Thread { watchLinks(api) }.start()
        val dm = getSystemService(DisplayManager::class.java)
        rotation = object : DisplayManager.DisplayListener {
            var wide = screenSize().let { it.first > it.second }
            override fun onDisplayChanged(id: Int) {
                if (id != android.view.Display.DEFAULT_DISPLAY) return
                val w = screenSize().let { it.first > it.second }
                if (w != wide) { wide = w; turned = true }
            }
            override fun onDisplayAdded(id: Int) {}
            override fun onDisplayRemoved(id: Int) {}
        }.also { dm.registerDisplayListener(it, Handler(Looper.getMainLooper())) }
        return START_NOT_STICKY
    }

    private fun notice(text: String): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel("share", "Screen share", NotificationManager.IMPORTANCE_LOW))
        val stop = PendingIntent.getService(this, 0, Intent(this, ScreenService::class.java).setAction("stop"), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, "share")
            .setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Sharing screen with your laptop")
            .setContentText(text)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .build()
    }

    private fun say(text: String) = getSystemService(NotificationManager::class.java).notify(1, notice(text))

    /** Full screen size in pixels as the phone is held now (status and navigation bars included). */
    @Suppress("DEPRECATION")
    private fun screenSize(): Pair<Int, Int> {
        val p = android.graphics.Point()
        getSystemService(DisplayManager::class.java).getDisplay(android.view.Display.DEFAULT_DISPLAY).getRealSize(p)
        return p.x to p.y
    }

    /** One stream per link; on a drop or a better link, re-encode for the new link and go on. */
    private fun run(api: Api, proj: MediaProjection, first: String) {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        var host: String? = first
        val dpi = resources.displayMetrics.densityDpi
        while (running) {
            val h = host ?: Links.candidates(prefs).firstOrNull { api.ping(it) }
            if (h == null) { say(Links.lostMessage(Links.mode(prefs)).substringBefore('\n')); Thread.sleep(2000); continue }
            val q = quality(h)
            val (sw, sh) = screenSize()
            val enc = h264(sw, sh, q) ?: h264(sw, sh, q.copy(fps = 60)) // some encoders refuse 120 fps outright
            if (enc == null) { jpegOnly(api, proj, h, sw, sh, dpi); return }
            val (codec, surface, size) = enc
            val fps = codec.outputFormat.let { runCatching { it.getInteger(MediaFormat.KEY_FRAME_RATE) }.getOrDefault(q.fps) }
            val d = display
            if (d == null) display = proj.createVirtualDisplay("phone-bridge", size.first, size.second, dpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, surface, null, null)
            else { d.resize(size.first, size.second, dpi); d.surface = surface }
            say("Encrypted with TLS 1.3 · " + Links.name(h) + " · ${size.first}×${size.second} · up to $fps fps" + (if (Control.on) " · laptop can control" else "") + ". Tap Stop to end.")
            relink = false
            turned = false
            try { streamH264(api, h, codec) } catch (e: Exception) { host = null } // link dropped: find the next one
            display?.surface = null
            runCatching { codec.stop() }
            codec.release()
            surface.release()
            if (relink) host = relinkTo
        }
    }

    @Volatile private var relinkTo: String? = null

    /** Auto mode: when a better link appears mid-share (cable, or home Wi-Fi after Tailscale), move there (after [Links.UPGRADE_AFTER] answers). */
    private fun watchLinks(api: Api) {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        var hits = 0
        while (running) {
            Thread.sleep(Links.CHECK_MS)
            val up = current?.let { c -> Links.better(prefs, c).firstOrNull { Links.answers(this, prefs, api, it) } }
            hits = if (up != null) hits + 1 else 0
            if (up != null && hits >= Links.UPGRADE_AFTER) { hits = 0; relinkTo = up; relink = true }
        }
    }

    @Volatile private var current: String? = null

    /** Started H.264 encoder, its input surface and the size it encodes, or null if no encoder works. */
    private fun h264(sw: Int, sh: Int, q: Quality): Triple<MediaCodec, Surface, Pair<Int, Int>>? {
        val enc = runCatching { MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC) }.getOrNull() ?: return null
        val caps = runCatching { enc.codecInfo.getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC).videoCapabilities }.getOrNull()
        // Largest size the encoder handles at this frame rate: start at the link's limit, shrink 15% at a time.
        var scale = min(1f, q.maxSide.toFloat() / max(sw, sh))
        var w = 0; var h = 0
        for (t in 0 until 8) {
            w = (sw * scale).toInt() and 15.inv() // encoders like multiples of 16
            h = (sh * scale).toInt() and 15.inv()
            if (caps == null || caps.areSizeAndRateSupported(w, h, q.fps.toDouble())) break
            scale *= 0.85f
        }
        val bitrate = caps?.bitrateRange?.clamp(q.bitrate) ?: q.bitrate
        return runCatching {
            enc.configure(MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, w, h).apply {
                setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
                setInteger(MediaFormat.KEY_FRAME_RATE, q.fps)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1) // a viewer that opens late or falls behind recovers within ~1 s
                setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000) // keep frames coming on a still screen
                // Low latency (as scrcpy does): no B-frames to reorder, real-time priority.
                setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
                setInteger(MediaFormat.KEY_PRIORITY, 0)
                setInteger(MediaFormat.KEY_OPERATING_RATE, q.fps) // run the encoder fast enough for every frame
                if (Build.VERSION.SDK_INT >= 30) setInteger(MediaFormat.KEY_LATENCY, 1)
            }, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            val surface = enc.createInputSurface()
            enc.start()
            Triple(enc, surface, w to h)
        }.onFailure { enc.release() }.getOrNull()
    }

    /** `[u32 length][type: 0 config, 1 key, 2 delta][u64 time µs][H.264 Annex-B]` per encoder output. */
    private fun streamH264(api: Api, host: String, enc: MediaCodec) {
        val c = api.upload(host, "/screen264")
        current = host
        val ctl = Thread { control(api, host) }.apply { isDaemon = true; start() }
        val out = DataOutputStream(BufferedOutputStream(c.outputStream, 256 * 1024))
        val info = MediaCodec.BufferInfo()
        try {
            while (running && !relink && !turned) {
                val i = enc.dequeueOutputBuffer(info, 100_000)
                if (i < 0) continue
                val b = enc.getOutputBuffer(i)!!
                val data = ByteArray(info.size)
                b.position(info.offset)
                b.get(data)
                enc.releaseOutputBuffer(i, false)
                if (data.isEmpty()) continue
                val type = when {
                    info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0 -> 0
                    info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0 -> 1
                    else -> 2
                }
                out.writeInt(data.size + 9)
                out.writeByte(type)
                out.writeLong(info.presentationTimeUs)
                out.write(data)
                out.flush()
            }
            out.close()
            c.responseCode
        } finally {
            current = null
            c.disconnect()
            ctl.interrupt()
            controlConn?.disconnect()
        }
    }

    @Volatile private var controlConn: java.net.HttpURLConnection? = null

    /** Laptop mouse/keyboard lines, handed to [Control] on the main thread (gestures want it). Dropped if control is off. */
    private fun control(api: Api, host: String) {
        val main = Handler(Looper.getMainLooper())
        try {
            val c = api.conn(host, "/input", read = 0).also { controlConn = it }
            c.inputStream.bufferedReader().forEachLine { l -> main.post { Control.me?.handle(l) } }
        } catch (e: Exception) { /* share ended or link dropped; the next stream starts a new one */ }
    }

    /** Fallback when no H.264 encoder works: JPEG frames on one link until it ends. */
    private fun jpegOnly(api: Api, proj: MediaProjection, host: String, sw: Int, sh: Int, dpi: Int) {
        val scale = min(1f, 1280f / max(sw, sh))
        val w = (sw * scale).toInt() and 15.inv()
        val h = (sh * scale).toInt() and 15.inv()
        val r = ImageReader.newInstance(w, h, PixelFormat.RGBA_8888, 2)
        reader = r
        display = proj.createVirtualDisplay("phone-bridge", w, h, dpi, DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, r.surface, null, null)
        stream(api, host, r, w, h)
    }

    /** `[u32 length][JPEG]` frames, at most ~15 per second, only when the screen changed. */
    private fun stream(api: Api, host: String, r: ImageReader, w: Int, h: Int) {
        val c = api.upload(host, "/screen")
        val out = DataOutputStream(BufferedOutputStream(c.outputStream, 256 * 1024))
        val jpg = ByteArrayOutputStream()
        var raw: Bitmap? = null
        try {
            while (running) {
                val img = r.acquireLatestImage()
                if (img == null) { Thread.sleep(30); continue }
                val plane = img.planes[0]
                val rowPx = plane.rowStride / plane.pixelStride // rows may be padded
                if (raw == null || raw.width != rowPx) raw = Bitmap.createBitmap(rowPx, h, Bitmap.Config.ARGB_8888)
                raw!!.copyPixelsFromBuffer(plane.buffer)
                img.close()
                val frame = if (rowPx == w) raw!! else Bitmap.createBitmap(raw!!, 0, 0, w, h)
                jpg.reset()
                frame.compress(Bitmap.CompressFormat.JPEG, 60, jpg)
                out.writeInt(jpg.size())
                jpg.writeTo(out)
                out.flush()
                Thread.sleep(66)
            }
            out.close()
            c.responseCode
        } finally {
            c.disconnect()
        }
    }

    override fun onDestroy() {
        running = false
        rotation?.let { getSystemService(DisplayManager::class.java).unregisterDisplayListener(it) }
        active = false
        display?.release()
        reader?.close()
        projection?.stop()
        super.onDestroy()
    }
}
