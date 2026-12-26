package dev.phonebridge

import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.BatteryManager
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import org.json.JSONObject

/**
 * Collects live phone status using zero sensitive permissions (no Location, no READ_PHONE_STATE):
 * friendly device name, battery/charging, Wi-Fi/cellular transport, ringer, DND, power saver, airplane.
 */
object DeviceStatus {
    fun friendlyName(c: Context): String {
        val raw = runCatching { Settings.Global.getString(c.contentResolver, "device_name") }.getOrNull()?.trim()
        if (!raw.isNullOrEmpty()) return raw
        val m = Build.MANUFACTURER.orEmpty().trim()
        val model = Build.MODEL.orEmpty().trim()
        return if (model.startsWith(m, ignoreCase = true)) model else "$m $model".trim().ifEmpty { "Android phone" }
    }

    fun localLabel(c: Context): String {
        val nick = c.getSharedPreferences("pb", Context.MODE_PRIVATE).getString("phone_nick", null)?.trim()
        return if (!nick.isNullOrEmpty()) nick else friendlyName(c)
    }

    fun batteryInfo(c: Context): Triple<Int?, Boolean, String> {
        val i = runCatching { c.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) }.getOrNull()
            ?: return Triple(null, false, "")
        val level = i.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
        val scale = i.getIntExtra(BatteryManager.EXTRA_SCALE, -1)
        val pct = if (level >= 0 && scale > 0) (level * 100 / scale).coerceIn(0, 100) else null
        val status = i.getIntExtra(BatteryManager.EXTRA_STATUS, -1)
        val pluggedInt = i.getIntExtra(BatteryManager.EXTRA_PLUGGED, 0)
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL && pluggedInt != 0
        val plugged = when (pluggedInt) {
            BatteryManager.BATTERY_PLUGGED_AC -> "ac"
            BatteryManager.BATTERY_PLUGGED_USB -> "usb"
            BatteryManager.BATTERY_PLUGGED_WIRELESS -> "wireless"
            else -> ""
        }
        return Triple(pct, charging, plugged)
    }

    fun collect(c: Context): JSONObject {
        val (pct, charging, plugged) = batteryInfo(c)
        val cm = c.getSystemService(ConnectivityManager::class.java)
        val caps = runCatching { cm?.getNetworkCapabilities(cm.activeNetwork) }.getOrNull()
        val wifi = caps?.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) == true
        val cellular = caps?.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) == true

        val am = c.getSystemService(AudioManager::class.java)
        val ringer = when (runCatching { am?.ringerMode }.getOrNull()) {
            AudioManager.RINGER_MODE_NORMAL -> "ring"
            AudioManager.RINGER_MODE_VIBRATE -> "vibrate"
            AudioManager.RINGER_MODE_SILENT -> "silent"
            else -> ""
        }
        val nm = c.getSystemService(NotificationManager::class.java)
        val dnd = runCatching {
            val f = nm?.currentInterruptionFilter ?: NotificationManager.INTERRUPTION_FILTER_ALL
            f != NotificationManager.INTERRUPTION_FILTER_ALL && f != NotificationManager.INTERRUPTION_FILTER_UNKNOWN
        }.getOrDefault(false)
        val pm = c.getSystemService(PowerManager::class.java)
        val powerSaver = runCatching { pm?.isPowerSaveMode == true }.getOrDefault(false)
        val airplane = runCatching {
            Settings.Global.getInt(c.contentResolver, Settings.Global.AIRPLANE_MODE_ON, 0) == 1
        }.getOrDefault(false)

        return JSONObject().apply {
            val pi = runCatching { c.packageManager.getPackageInfo(c.packageName, 0) }.getOrNull()
            val vCode = if (android.os.Build.VERSION.SDK_INT >= 28) pi?.longVersionCode?.toInt() else @Suppress("DEPRECATION") pi?.versionCode
            put("friendlyName", localLabel(c))
            put("model", Build.MODEL.orEmpty())
            if (pct != null) put("battery", pct)
            put("charging", charging)
            put("plugged", plugged)
            put("wifi", wifi)
            put("cellular", cellular)
            put("ringer", ringer)
            put("dnd", dnd)
            put("powerSaver", powerSaver)
            put("airplane", airplane)
            if (vCode != null) put("appVersionCode", vCode)
            put("appVersionName", pi?.versionName.orEmpty())
        }
    }

    fun push(c: Context, api: Api, host: String) {
        runCatching {
            val conn = api.conn(host, "/status", "POST", collect(c).toString(), timeout = 2500, read = 3000)
            conn.disconnect()
        }
    }
}
