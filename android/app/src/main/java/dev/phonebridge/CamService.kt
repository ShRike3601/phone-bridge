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
import android.graphics.ImageFormat
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import java.io.DataOutputStream
import java.net.HttpURLConnection

/**
 * Streams the Android camera as length-prefixed JPEG frames over TLS 1.3 (`POST /cam`) so the PC
 * can display it as a webcam preview, save snapshots, or feed it into OBS Browser Source.
 */
class CamService : Service() {
    @Volatile private var running = false
    private var camThread: HandlerThread? = null
    private var camHandler: Handler? = null
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var reader: ImageReader? = null
    @Volatile private var outStream: DataOutputStream? = null
    @Volatile private var conn: HttpURLConnection? = null
    @Volatile private var useFront = false
    @Volatile private var torchOn = false
    private var previewBuilder: CaptureRequest.Builder? = null
    @Volatile private var lastSentMs = 0L

    override fun onBind(i: Intent?): IBinder? = null

    override fun onStartCommand(i: Intent?, flags: Int, startId: Int): Int {
        when (i?.action) {
            "stop" -> {
                running = false
                notifyState(false)
                Thread { runCatching { conn?.disconnect() } }.start()
                closeCamera()
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf()
                return START_NOT_STICKY
            }
            "flip" -> { useFront = !useFront; torchOn = false; reopenCamera(); updateNotice(); return START_STICKY }
            "torch" -> {
                if (!useFront) {
                    torchOn = !torchOn
                    previewBuilder?.set(CaptureRequest.FLASH_MODE, if (torchOn) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF)
                    runCatching { session?.setRepeatingRequest(previewBuilder!!.build(), null, camHandler) }
                    updateNotice()
                }
                return START_STICKY
            }
        }
        if (checkSelfPermission(android.Manifest.permission.CAMERA) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            notifyState(false); stopSelf(); return START_NOT_STICKY
        }
        notifyState(true)
        startForeground(ID, notice(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA)
        if (!running) {
            running = true
            camThread = HandlerThread("pb-cam").apply { start() }
            camHandler = Handler(camThread!!.looper)
            Thread { connectAndStream() }.start()
        }
        return START_NOT_STICKY
    }

    private fun connectAndStream() {
        val prefs = getSharedPreferences("pb", MODE_PRIVATE)
        val fp = prefs.getString("fp", "") ?: ""
        val port = prefs.getInt("port", 0)
        if (fp.isEmpty() || port == 0) { stopSelf(); return }
        val api = Api(fp, Vault.get(prefs), port)
        val host = Links.candidates(prefs).firstOrNull { Links.answers(this, prefs, api, it, 6000) }
        if (host == null) { stopSelf(); return }
        try {
            val c = api.upload(host, "/cam?front=$useFront&torch=$torchOn").also { conn = it }
            c.setRequestProperty("Content-Type", "application/octet-stream")
            outStream = DataOutputStream(c.outputStream)
            camHandler?.post { openCamera() }
            while (running) { Thread.sleep(250) }
            runCatching { outStream?.flush(); outStream?.close(); c.responseCode }
        } catch (_: Exception) {
        } finally {
            conn?.disconnect()
            stopSelf()
        }
    }

    private fun reopenCamera() {
        camHandler?.post {
            closeCamera()
            if (running) openCamera()
        }
    }

    @SuppressLint("MissingPermission")
    private fun openCamera() {
        val mgr = getSystemService(CameraManager::class.java)
        val wantFacing = if (useFront) CameraCharacteristics.LENS_FACING_FRONT else CameraCharacteristics.LENS_FACING_BACK
        val camId = mgr.cameraIdList.firstOrNull { id ->
            mgr.getCameraCharacteristics(id).get(CameraCharacteristics.LENS_FACING) == wantFacing
        } ?: mgr.cameraIdList.firstOrNull() ?: run { stopSelf(); return }

        val chars = mgr.getCameraCharacteristics(camId)
        val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
        val sizes = map?.getOutputSizes(ImageFormat.JPEG)?.filter { it.width <= 1280 && it.height <= 960 } ?: emptyList()
        val chosen = sizes.maxByOrNull { it.width * it.height } ?: android.util.Size(640, 480)

        reader = ImageReader.newInstance(chosen.width, chosen.height, ImageFormat.JPEG, 2).apply {
            setOnImageAvailableListener({ r ->
                val img = r.acquireLatestImage() ?: return@setOnImageAvailableListener
                try {
                    val now = System.currentTimeMillis()
                    if (now - lastSentMs < 55) return@setOnImageAvailableListener // ~18 fps crisp & light
                    val buf = img.planes[0].buffer
                    val bytes = ByteArray(buf.remaining())
                    buf.get(bytes)
                    val out = outStream ?: return@setOnImageAvailableListener
                    synchronized(out) {
                        out.writeInt(bytes.size)
                        out.write(bytes)
                        out.flush()
                    }
                    lastSentMs = now
                } catch (_: Exception) {
                    if (running) stopSelf()
                } finally {
                    img.close()
                }
            }, camHandler)
        }

        runCatching {
            mgr.openCamera(camId, object : CameraDevice.StateCallback() {
                override fun onOpened(dev: CameraDevice) {
                    camera = dev
                    val surf = reader?.surface ?: return
                    @Suppress("DEPRECATION")
                    dev.createCaptureSession(listOf(surf), object : CameraCaptureSession.StateCallback() {
                        override fun onConfigured(s: CameraCaptureSession) {
                            session = s
                            val b = dev.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW).apply {
                                addTarget(surf)
                                set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)
                                set(CaptureRequest.JPEG_QUALITY, 72.toByte())
                                if (torchOn && !useFront) set(CaptureRequest.FLASH_MODE, CaptureRequest.FLASH_MODE_TORCH)
                            }
                            previewBuilder = b
                            runCatching { s.setRepeatingRequest(b.build(), null, camHandler) }
                        }
                        override fun onConfigureFailed(s: CameraCaptureSession) { stopSelf() }
                    }, camHandler)
                }
                override fun onDisconnected(dev: CameraDevice) { dev.close(); stopSelf() }
                override fun onError(dev: CameraDevice, error: Int) { dev.close(); stopSelf() }
            }, camHandler)
        }.onFailure { stopSelf() }
    }

    private fun closeCamera() {
        runCatching { session?.close() }; session = null
        runCatching { camera?.close() }; camera = null
        runCatching { reader?.close() }; reader = null
    }

    override fun onDestroy() {
        running = false
        notifyState(false)
        closeCamera()
        runCatching { camThread?.quitSafely() }
        runCatching { outStream?.close() }
        Thread { runCatching { conn?.disconnect() } }.start()
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    private fun updateNotice() {
        getSystemService(NotificationManager::class.java).notify(ID, notice())
    }

    private fun notice(): Notification {
        val nm = getSystemService(NotificationManager::class.java)
        nm.createNotificationChannel(NotificationChannel("media", "Camera & Mic", NotificationManager.IMPORTANCE_LOW))
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val stop = PendingIntent.getService(this, 10, Intent(this, CamService::class.java).setAction("stop"), PendingIntent.FLAG_IMMUTABLE)
        val flip = PendingIntent.getService(this, 11, Intent(this, CamService::class.java).setAction("flip"), PendingIntent.FLAG_IMMUTABLE)
        val torch = PendingIntent.getService(this, 12, Intent(this, CamService::class.java).setAction("torch"), PendingIntent.FLAG_IMMUTABLE)
        return Notification.Builder(this, "media")
            .setSmallIcon(R.drawable.ic_fg)
            .setContentTitle("Sharing camera with PC")
            .setContentText((if (useFront) "Front" else "Back") + " camera · TLS 1.3")
            .setContentIntent(open)
            .setOngoing(true)
            .addAction(Notification.Action.Builder(null, "Flip", flip).build())
            .addAction(Notification.Action.Builder(null, if (torchOn) "Flash off" else "Flash", torch).build())
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .build()
    }

    companion object {
        private const val ID = 6
        @Volatile var active = false
        @Volatile var onStateChanged: (() -> Unit)? = null
        private fun notifyState(v: Boolean) {
            if (active != v) {
                active = v
                Handler(android.os.Looper.getMainLooper()).post { onStateChanged?.invoke() }
            }
        }
        fun start(c: Context) = c.startForegroundService(Intent(c, CamService::class.java))
        fun stop(c: Context) {
            notifyState(false)
            runCatching { c.stopService(Intent(c, CamService::class.java)) }
        }
        fun command(c: Context, action: String) = c.startService(Intent(c, CamService::class.java).setAction(action))
    }
}
