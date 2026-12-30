package dev.phonebridge

import android.app.Activity
import android.app.AlertDialog
import android.app.Dialog
import android.content.ContentValues
import android.content.Intent
import android.content.SharedPreferences
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.Matrix
import android.media.ExifInterface
import android.net.Uri
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.Bundle
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.text.TextUtils
import android.text.format.Formatter
import android.util.LruCache
import android.view.GestureDetector
import android.view.Menu
import android.view.MenuItem
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.EditText
import android.widget.GridView
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.FileProvider
import com.google.zxing.integration.android.IntentIntegrator
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.math.abs

@Suppress("DEPRECATION", "OVERRIDE_DEPRECATION")
class MainActivity : Activity() {
    companion object { const val ACTION_SHARE = "dev.phonebridge.SHARE_SCREEN" }
    private val io = Executors.newSingleThreadExecutor()
    private val imgPool = Executors.newFixedThreadPool(4) // thumbnails and full images, off the main queue
    private val thumbs = object : LruCache<String, Bitmap>(24 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.byteCount
    }
    internal lateinit var prefs: SharedPreferences
    private lateinit var title: TextView
    private lateinit var status: TextView
    private lateinit var grid: GridView
    @Volatile internal var host: String? = null
    internal val stack = ArrayList<String>() // folder path stack; empty = the shared roots
    internal val names = ArrayList<String>() // folder names, parallel to stack, for the title
    private fun here() = names.lastOrNull() ?: "PC"
    // Selection (hold an item, then drag across others, like the phone's Files app): indices into [entries].
    private val picked = sortedSetOf<Int>()
    private var dragging = false
    private var anchor = -1
    private var base = emptySet<Int>()
    private lateinit var crumbs: LinearLayout
    private lateinit var barNormal: View
    private lateinit var barSelect: View
    private lateinit var selTitle: TextView
    private lateinit var actions: View
    private lateinit var delBtn: View
    private var entries: List<JSONObject> = emptyList() // what the grid shows: sorted and filtered
    private var all: List<JSONObject> = emptyList() // the folder as the laptop sent it
    private var filter = ""
    private var gallery = false // folder holds pictures: show a thumbnail grid instead of a list
    private var screen = "home" // "home", "files" or "settings": which view fills [root]
    internal var pairing = false
    internal var lastError: String? = null // why the laptop could not be reached, shown on home
    private lateinit var filesView: View

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        prefs = getSharedPreferences("pb", MODE_PRIVATE)
        title = displayLabel("PC", 24f, bold = true).apply {
            maxLines = 1; ellipsize = TextUtils.TruncateAt.MIDDLE
            setOnClickListener { if (busy) cancelled = true } // tap during a transfer: cancel it
        }
        status = monoLabel("", 11f, col(R.color.sub)).apply { setPadding(dp(20), 0, dp(20), dp(8)) }
        grid = GridView(this).apply {
            horizontalSpacing = dp(8); verticalSpacing = dp(8)
            setPadding(dp(12), dp(4), dp(12), dp(112)); clipToPadding = false // room above the action bar
            selector = android.graphics.drawable.ColorDrawable(0) // rows draw their own pressed and picked look
            isFastScrollEnabled = true
        }
        empty = label("", 15f, col(R.color.sub), light = true).apply { gravity = android.view.Gravity.CENTER; visibility = View.GONE }
        crumbs = LinearLayout(this).apply { gravity = android.view.Gravity.CENTER_VERTICAL; setPadding(dp(14), 0, dp(14), dp(4)) }
        barNormal = topBar(title, { onBackPressed() },
            iconButton(R.drawable.ic_search, "Find in this folder") { find() },
            iconButton(R.drawable.ic_sort, "Sort") { chooseSort() })
        selTitle = displayLabel("", 22f, bold = true)
        barSelect = LinearLayout(this).apply {
            gravity = android.view.Gravity.CENTER_VERTICAL; minimumHeight = dp(64); setPadding(dp(4), dp(4), dp(8), dp(4))
            addView(iconButton(R.drawable.ic_close, "Cancel selection") { setPicked(emptySet()) })
            addView(selTitle, lp(0, WRAP, 1f))
            addView(iconButton(R.drawable.ic_select_all, "Select all") { setPicked(entries.indices.toSet()) })
            visibility = View.GONE
        }
        delBtn = action(R.drawable.ic_delete, "Delete", col(R.color.danger)) { val sel = pickedEntries(); setPicked(emptySet()); delete(sel) }
        actions = LinearLayout(this).apply {
            background = rounded(col(R.color.card), 24, strokeColor = col(R.color.line)); elevation = dp(10).toFloat()
            setPadding(dp(8), dp(6), dp(8), dp(6))
            addView(action(R.drawable.ic_download, "Save to phone", col(R.color.text)) { val sel = pickedEntries(); setPicked(emptySet()); save(sel) }, lp(0, WRAP, 1f))
            addView(delBtn, lp(0, WRAP, 1f))
            visibility = View.GONE
        }
        filesView = vbox().apply {
            addView(barNormal)
            addView(barSelect)
            addView(android.widget.HorizontalScrollView(context).apply { isHorizontalScrollBarEnabled = false; addView(crumbs) })
            addView(status)
            addView(android.widget.FrameLayout(context).apply {
                addView(grid)
                addView(empty)
                addView(actions, android.widget.FrameLayout.LayoutParams(MATCH, WRAP, android.view.Gravity.BOTTOM).apply { setMargins(dp(16), 0, dp(16), dp(16)) })
            }, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        }
        root = android.widget.FrameLayout(this).apply {
            fitsSystemWindows = true
            background = editorialBackdrop()
        }
        setContentView(root)
        grid.emptyView = empty
        grid.setOnItemClickListener { _, _, i, _ -> if (picked.isEmpty()) tap(i) else setPicked(if (i in picked) picked - i else picked + i) }
        grid.setOnItemLongClickListener { v, _, i, _ ->
            v.performHapticFeedback(android.view.HapticFeedbackConstants.LONG_PRESS)
            dragging = true; anchor = i; base = picked.toSet()
            setPicked(base + i)
            true
        }
        grid.setOnTouchListener { _, ev -> dragTouch(ev) }
        // Light/dark switch or rotation rebuilds the activity: come back to the same screen and folder.
        state?.let { b ->
            screen = b.getString("screen") ?: "home"
            b.getStringArrayList("stack")?.let { stack.addAll(it) }
            b.getStringArrayList("names")?.let { names.addAll(it) }
        }
        refresh()
        handle(intent)
    }

    /** Shows one screen; home and settings are rebuilt each time so they always show the current state. */
    internal fun go(s: String, animate: Boolean = true) {
        screen = s
        root.removeAllViews()
        root.addView(when (s) { "files" -> filesView; "settings" -> settingsView(); else -> homeView(animate = animate) })
    }

    private fun redrawHome() { if (screen == "home") go("home", animate = false) }

    internal fun openFiles() {
        go("files")
        load()
    }

    // ---------- optional app lock ----------

    private lateinit var root: android.widget.FrameLayout
    private lateinit var empty: TextView
    private var unlocked = false
    private var leftAt = 0L

    override fun onStop() {
        super.onStop()
        leftAt = System.currentTimeMillis()
        ui.removeCallbacks(watch)
        CamService.onStateChanged = null
        MicService.onStateChanged = null
        ScreenService.onStateChanged = null
    }

    override fun onStart() {
        super.onStart()
        ui.removeCallbacks(watch)
        ui.postDelayed(watch, Links.CHECK_MS)
        val sync: () -> Unit = { redrawHome() }
        CamService.onStateChanged = sync
        MicService.onStateChanged = sync
        ScreenService.onStateChanged = sync
    }

    /** With the lock on, the app hides its content until fingerprint/face/PIN succeeds; re-locks after a minute away. */
    override fun onResume() {
        super.onResume()
        if (screen == "settings") go("settings", animate = false)
        else redrawHome() // share state may have changed while away
        val lock = prefs.getBoolean("lock", false)
        // With the lock on, the Recents thumbnail and screenshots don't show the files either.
        if (lock) window.addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        else window.clearFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        if (!lock) { root.visibility = View.VISIBLE; return }
        if (unlocked && System.currentTimeMillis() - leftAt < 60_000) return
        unlocked = false
        root.visibility = View.INVISIBLE
        val b = android.hardware.biometrics.BiometricPrompt.Builder(this).setTitle("Unlock Phone Bridge Link")
        if (Build.VERSION.SDK_INT >= 30) {
            b.setAllowedAuthenticators(android.hardware.biometrics.BiometricManager.Authenticators.BIOMETRIC_STRONG or
                android.hardware.biometrics.BiometricManager.Authenticators.DEVICE_CREDENTIAL)
        } else @Suppress("DEPRECATION") b.setDeviceCredentialAllowed(true)
        b.build().authenticate(android.os.CancellationSignal(), mainExecutor, object : android.hardware.biometrics.BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(r: android.hardware.biometrics.BiometricPrompt.AuthenticationResult) {
                unlocked = true
                root.visibility = View.VISIBLE
            }
            override fun onAuthenticationError(code: Int, msg: CharSequence) {
                // No screen lock or biometrics set up on the phone: a lock could never open, so drop it.
                if (code in setOf(11, 12, 14)) { // NO_BIOMETRICS, HW_NOT_PRESENT, NO_DEVICE_CREDENTIAL
                    prefs.edit().putBoolean("lock", false).apply()
                    unlocked = true
                    root.visibility = View.VISIBLE
                    toast("App lock turned off: set up a screen lock on the phone first")
                } else finish()
            }
        })
    }

    override fun onNewIntent(i: Intent) {
        super.onNewIntent(i)
        handle(i)
    }

    override fun onActivityResult(req: Int, res: Int, data: Intent?) {
        super.onActivityResult(req, res, data)
        if (req == reqShare) {
            if (res != RESULT_OK || data == null) return
            // Find the laptop first so the service starts with a working address.
            bg({ findHost() }) { h ->
                startForegroundService(Intent(this, ScreenService::class.java)
                    .putExtra("code", res).putExtra("data", data)
                    .putExtra("fp", prefs.getString("fp", "")).putExtra("token", Vault.get(prefs))
                    .putExtra("port", prefs.getInt("port", 0)).putExtra("host", h))
                toast("Sharing screen with your PC")
            }
            return
        }
        if (req == reqPickFolder) {
            val u = data?.data ?: return
            val (label, mode) = PhoneShare.addTree(this, u, pendingPickMode)
            val mTxt = if (mode == "editor") "Editor" else "Viewer"
            toast("Shared \"$label\" ($mTxt)")
            pendingPickMode = "viewer"
            go("settings")
            return
        }
        if (req == reqSendFiles) {
            if (res != RESULT_OK || data == null) return
            val uris = mutableListOf<Uri>()
            data.data?.let { uris.add(it) }
            data.clipData?.let { cd -> for (i in 0 until cd.itemCount) cd.getItemAt(i).uri?.let { uris.add(it) } }
            if (uris.isNotEmpty()) sendNow(uris.distinct(), null)
            return
        }
        IntentIntegrator.parseActivityResult(req, res, data)?.contents?.let { pair(Uri.parse(it)) }
    }

    override fun onSaveInstanceState(out: Bundle) {
        super.onSaveInstanceState(out)
        out.putString("screen", screen)
        out.putStringArrayList("stack", stack)
        out.putStringArrayList("names", names)
    }

    override fun onBackPressed() {
        when {
            screen == "files" && picked.isNotEmpty() -> setPicked(emptySet())
            screen == "settings" -> go("home")
            screen != "files" -> super.onBackPressed()
            filter.isNotEmpty() -> { filter = ""; show(all); title.text = here() }
            stack.isNotEmpty() -> { stack.removeAt(stack.size - 1); names.removeAt(names.size - 1); load() }
            else -> go("home")
        }
    }

    internal fun paired() = prefs.contains("token_enc") || prefs.contains("token")
    internal fun on() = prefs.getBoolean("on", true)
    private fun api() = Api(prefs.getString("fp", "")!!, Vault.get(prefs), prefs.getInt("port", 0))
    internal fun toast(s: String) = Toast.makeText(this, s, Toast.LENGTH_SHORT).show()

    /** Redraws for the pairing / on-off state: at start, after pairing or forgetting, and on bridge on/off. */
    internal fun refresh() {
        if (paired() && on()) linkUp()
        when {
            screen == "settings" -> go("settings")
            screen == "files" && paired() && on() -> { go("files"); load() }
            else -> { go("home"); connect() }
        }
    }

    internal fun scanQr() {
        lastError = null
        redrawHome()
        IntentIntegrator(this).setOrientationLocked(false).setBeepEnabled(false).setPrompt("Scan the QR on your PC").initiateScan()
    }

    /** Home: find the laptop and ask its friendly name (kept in prefs so home shows it offline too). */
    internal fun connect() {
        if (!paired() || !on()) return
        WifiDirect.resetCooldown()
        lastError = null
        redrawHome()
        io.execute {
            val r = runCatching {
                val h = findHost()
                // Older laptops have no /info (404): keep the saved name or "your laptop".
                runCatching {
                    val info = JSONObject(api().get(h, "/info"))
                    val ed = prefs.edit()
                    info.optString("name").takeIf { it.isNotBlank() }?.let { ed.putString("laptop", it) }
                    if (info.has("latestAndroidCode")) ed.putInt("latest_code", info.optInt("latestAndroidCode"))
                    info.optString("latestAndroidVersion").takeIf { it.isNotBlank() }?.let { ed.putString("latest_ver", it) }
                    info.optString("androidUpdateUrl").takeIf { it.startsWith("https://") }?.let { ed.putString("update_url", it) }
                    ed.apply()
                }
                DeviceStatus.push(this, api(), h)
                // Also nudge LinkService out of any retry backoff so `/events` opens immediately on the PC.
                runCatching { startForegroundService(Intent(this, LinkService::class.java).setAction("retry")) }
            }
            runOnUiThread {
                r.exceptionOrNull()?.let { e -> host = null; lastError = e.message ?: "$e" }
                redrawHome()
            }
        }
    }

    // ---------- home tiles and settings actions ----------

    internal fun toggleShare() {
        if (ScreenService.active) {
            startService(Intent(this, ScreenService::class.java).setAction("stop"))
            ui.postDelayed({ redrawHome() }, 600)
        } else if (on()) shareScreen() else toast("Turn the bridge on first")
    }

    /** Link mode list comes from [Links.MODES], so new links show up here by themselves. */
    internal fun chooseLink() {
        val modes = Links.MODES
        AlertDialog.Builder(this).setTitle("How to reach the PC")
            .setSingleChoiceItems(modes.map { Links.label(it) }.toTypedArray(), modes.indexOf(Links.mode(prefs))) { d, i ->
                val picked = modes[i]
                d.dismiss()
                if (picked == "wifidirect") {
                    switchToWifiDirect()
                } else {
                    val wasWd = Links.mode(prefs) == "wifidirect" || prefs.getBoolean("wd_req", false)
                    val prevHost = host
                    WifiDirect.resetCooldown()
                    host = null
                    prefs.edit().putString("link", picked).apply()
                    refresh()
                    if (wasWd) stopPcWifiDirect(prevHost)
                }
            }.show()
    }

    internal fun openWifiPanel() {
        startActivity(Intent(android.provider.Settings.Panel.ACTION_WIFI))
    }

    private fun switchToWifiDirect() {
        toast("Turning Wi-Fi Direct on…")
        val cur = host
        io.execute {
            val api = api()
            val reach = listOfNotNull(cur).plus(Links.candidates(prefs).filter { it != WifiDirect.host }).distinct()
            for (h in reach) {
                val ok = runCatching {
                    val resp = api.conn(h, "/wifidirect/start", "POST", "", timeout = 3000, read = 15_000).inputStream.bufferedReader().use { it.readText() }
                    val wd = JSONObject(resp)
                    WifiDirect.save(prefs, wd.optString("ssid"), wd.optString("pass"), wd.optString("bssid").ifBlank { null })
                    prefs.edit().putBoolean("wd_req", true).apply()
                }.isSuccess
                if (ok) break
            }
            runOnUiThread {
                WifiDirect.resetCooldown()
                host = null
                prefs.edit().putString("link", "wifidirect").apply()
                if (!WifiDirect.isWifiEnabled(this)) openWifiPanel()
                refresh()
            }
        }
    }

    private fun stopPcWifiDirect(knownHost: String?) {
        io.execute {
            val api = api()
            val reach = listOfNotNull(knownHost).plus(Links.candidates(prefs)).distinct()
            for (h in reach) {
                if (runCatching { api.conn(h, "/wifidirect/stop", "POST", "", timeout = 2500).disconnect() }.isSuccess) {
                    prefs.edit().putBoolean("wd_req", false).apply()
                    break
                }
            }
        }
    }

    internal fun sendClip() {
        val cm = getSystemService(android.content.ClipboardManager::class.java)
        val text = cm.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(this)?.toString()
        if (text.isNullOrEmpty()) toast("Clipboard is empty")
        else bg({ api().conn(findHost(), "/clipboard", "POST", text).disconnect() }) { toast("Copied to the PC clipboard") }
    }

    internal fun getClip() = bg({ api().get(findHost(), "/clipboard") }) { t ->
        getSystemService(android.content.ClipboardManager::class.java)
            .setPrimaryClip(android.content.ClipData.newPlainText("From PC", t))
        toast(if (t.isEmpty()) "PC clipboard is empty" else "Copied from the PC")
    }

    internal fun toggleLock() {
        val v = !prefs.getBoolean("lock", false)
        prefs.edit().putBoolean("lock", v).apply()
        unlocked = true // don't lock the user out right now; applies next time
        toast(if (v) "App lock on: unlock needed after a minute away" else "App lock off")
        go(screen)
    }

    private fun chooseSort() {
        val keys = arrayOf("name", "date", "size")
        AlertDialog.Builder(this).setTitle("Sort by")
            .setSingleChoiceItems(arrayOf("Name", "Date (newest first)", "Size (largest first)"), keys.indexOf(prefs.getString("sort", "name"))) { d, i ->
                prefs.edit().putString("sort", keys[i]).apply()
                d.dismiss()
                show(all)
            }.show()
    }

    private fun find() {
        val input = EditText(this).apply { hint = "Part of a name"; setSingleLine() }
        AlertDialog.Builder(this).setTitle("Find in this folder").setView(input).setPositiveButton("Find") { _, _ ->
            filter = input.text.toString().trim()
            show(all)
            title.text = if (filter.isEmpty()) here() else "${here()} · \"$filter\" (back to clear)"
        }.setNegativeButton("Cancel", null).show()
    }

    /** The always-on link notification (Disconnect button); it needs the notification permission to show. */
    private fun linkUp() {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED)
            requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 9)
        LinkService.start(this)
    }

    /** Off = the app makes no network connections at all, and any screen share stops. */
    internal fun setOn(v: Boolean) {
        prefs.edit().putBoolean("on", v).apply()
        if (!v) {
            val prevHost = host
            val hadWd = Links.mode(prefs) == "wifidirect" || prefs.getBoolean("wd_req", false)
            LinkService.stop(this)
            if (ScreenService.active) startService(Intent(this, ScreenService::class.java).setAction("stop"))
            host = null
            stack.clear(); names.clear()
            show(emptyList())
            status.text = ""
            if (hadWd) stopPcWifiDirect(prevHost)
        }
        refresh()
    }

    private fun handle(i: Intent?) {
        when (i?.action) {
            Intent.ACTION_SEND, Intent.ACTION_SEND_MULTIPLE -> sendToLaptop(i)
            Intent.ACTION_VIEW -> i.data?.let { confirmPair(it) }
            ACTION_SHARE -> if (paired() && on()) shareScreen() else toast("Pair and turn the bridge on first")
        }
    }

    // ---------- "Send to laptop" from other apps' Share menu ----------

    @Suppress("DEPRECATION")
    private fun sendToLaptop(i: Intent) {
        if (!paired()) { toast("Pair with your PC first"); return }
        val all: List<Uri> = if (i.action == Intent.ACTION_SEND) listOfNotNull(i.getParcelableExtra(Intent.EXTRA_STREAM))
        else i.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM) ?: emptyList()
        // Only files another app hands over (content://), never file:// paths or our own private files.
        val uris = all.filter { it.scheme == "content" && it.authority != "$packageName.files" }
        val text = i.getStringExtra(Intent.EXTRA_TEXT)
        if (uris.isEmpty() && text == null) { toast("Nothing to send"); return }
        // Any app can start this screen with a file: the user says yes before anything leaves the phone.
        android.app.AlertDialog.Builder(this)
            .setTitle("Send to PC?")
            .setMessage(if (uris.isEmpty()) "Send the shared text to your PC?" else "Send ${uris.size} file(s) to your PC?")
            .setPositiveButton("Send") { _, _ -> sendNow(uris, text) }
            .setNegativeButton("Cancel", null)
            .show()
    }

    private fun sendNow(uris: List<Uri>, text: String?) {
        toast("Sending to PC…")
        bg({
            if (uris.isEmpty()) send("shared-text.txt") { it.write(text!!.toByteArray()) }
            for (u in uris) {
                val name = contentResolver.query(u, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                    ?.use { c -> if (c.moveToFirst()) c.getString(0) else null } ?: "shared-file"
                send(safe(name)) { out -> contentResolver.openInputStream(u)!!.use { it.copyTo(out) } }
            }
            maxOf(uris.size, 1)
        }) { n ->
            toast("Sent $n to your PC (Downloads\\Phone Bridge)")
            title.text = here()
        }
    }

    private fun send(name: String, write: (java.io.OutputStream) -> Unit) {
        val c = api().upload(findHost(), "/upload?name=" + enc(name))
        c.setRequestProperty("Content-Type", "application/octet-stream")
        try {
            c.outputStream.use(write)
            val code = c.responseCode
            if (code != 200) throw IOException("PC answered HTTP $code")
        } finally {
            c.disconnect()
        }
    }

    private val reqShare = 7
    private val reqPickFolder = 14
    private val reqSendFiles = 15
    private val reqCamPerm = 16
    private val reqMicPerm = 17
    private var pendingPickMode = "viewer"

    internal fun pickShareFolder(mode: String = "viewer") {
        pendingPickMode = if (mode == "editor") "editor" else "viewer"
        var flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
        if (pendingPickMode == "editor") flags = flags or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).addFlags(flags), reqPickFolder)
    }

    internal fun openAllFilesPermission() {
        val i = if (Build.VERSION.SDK_INT >= 30) {
            Intent(android.provider.Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.parse("package:$packageName"))
        } else {
            Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName"))
        }
        runCatching { startActivity(i) }.onFailure {
            runCatching { startActivity(Intent(android.provider.Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)) }
        }
    }

    internal fun pickFilesToSend() {
        if (!paired() || !on()) { toast("Pair and turn the bridge on first"); return }
        startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true), reqSendFiles)
    }

    internal fun toggleCam() {
        if (CamService.active) {
            CamService.stop(this)
            ui.postDelayed({ redrawHome() }, 400)
            return
        }
        if (!on()) { toast("Turn the bridge on first"); return }
        if (checkSelfPermission(android.Manifest.permission.CAMERA) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(android.Manifest.permission.CAMERA), reqCamPerm)
        } else {
            CamService.start(this)
            toast("Phone camera streaming to PC")
            ui.postDelayed({ redrawHome() }, 400)
        }
    }

    internal fun toggleMic() {
        if (MicService.active) {
            MicService.stop(this)
            ui.postDelayed({ redrawHome() }, 400)
            return
        }
        if (!on()) { toast("Turn the bridge on first"); return }
        if (checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(android.Manifest.permission.RECORD_AUDIO), reqMicPerm)
        } else {
            MicService.start(this)
            toast("Phone mic streaming to PC")
            ui.postDelayed({ redrawHome() }, 400)
        }
    }

    /** Android shows its own consent prompt; nothing is captured unless the user accepts it. */
    /** Ask for the notification permission first (the Stop button lives there), then the capture consent. */
    private fun shareScreen() {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED)
            requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 8)
        else askCapture()
    }

    private fun askCapture() =
        startActivityForResult(getSystemService(android.media.projection.MediaProjectionManager::class.java).createScreenCaptureIntent(), reqShare)

    override fun onRequestPermissionsResult(req: Int, perms: Array<out String>, res: IntArray) {
        if (req == 8) askCapture()
        if (req == 9) LinkService.start(this) // re-post the notification now that it may show
        if (req == reqCamPerm && res.firstOrNull() == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            CamService.start(this); ui.postDelayed({ redrawHome() }, 400)
        }
        if (req == reqMicPerm && res.firstOrNull() == android.content.pm.PackageManager.PERMISSION_GRANTED) {
            MicService.start(this); ui.postDelayed({ redrawHome() }, 400)
        }
    }

    /** Runs [work] off the UI thread, then [done] on it. Any error drops the cached host so the next try rediscovers. */
    private fun <T> bg(work: () -> T, done: (T) -> Unit) = io.execute {
        val r = runCatching(work)
        runOnUiThread {
            r.fold(done) { e ->
                host = null
                val msg = e.message ?: "$e"
                if (screen == "files") title.text = "$msg\n(tap to retry)" else { lastError = msg; toast(msg); redrawHome() }
            }
        }
    }

    // ---------- pairing ----------

    /** Links can come from any app or web page, so a deep-link pairing always asks first. */
    private fun confirmPair(u: Uri) {
        val msg = (if (paired()) "This replaces the PC you paired before.\n\n" else "") +
            "Pair with the PC at ${u.getQueryParameter("h")}?"
        AlertDialog.Builder(this).setMessage(msg).setPositiveButton("Pair") { _, _ -> pair(u) }.setNegativeButton("Cancel", null).show()
    }

    private fun pair(u: Uri) {
        val fp = u.getQueryParameter("f")
        val t = u.getQueryParameter("t")
        val port = u.getQueryParameter("p")?.toIntOrNull()
        val qrHosts = u.getQueryParameter("h")?.split(',')?.filter { it.isNotBlank() && !it.startsWith("169.254.") } ?: emptyList()
        if (u.scheme != "phonebridge" || u.host != "pair" || fp == null || t == null || port == null || qrHosts.isEmpty()) {
            lastError = "That wasn't a Phone Bridge Link pairing QR. On your PC open Phones → Pair a phone and scan that code."
            toast("Not a Phone Bridge Link pairing code")
            redrawHome()
            return
        }
        // Try USB tunnel (127.0.0.1) first when plugged in (fails in ~1 ms when unplugged), then QR LAN/Tailscale hosts.
        val hosts = (listOf(Links.USB) + qrHosts).distinct()
        val wdSsid = u.getQueryParameter("w")
        val wdPass = u.getQueryParameter("k")
        val wdBssid = u.getQueryParameter("b")
        lastError = null
        pairing = true
        redrawHome()
        toast("Pairing with your PC…")
        io.execute {
            val r = runCatching {
                val api = Api(fp, null, port)
                val body = JSONObject().put("token", t).put("name", Build.MODEL).toString()
                var last: Exception = IOException("No address in the code")
                for (h in hosts) {
                    try {
                        val resp = api.conn(h, "/pair", "POST", body, timeout = 3500).inputStream.bufferedReader().use { it.readText() }
                        return@runCatching h to JSONObject(resp).getString("token")
                    } catch (e: Exception) {
                        android.util.Log.w("pb", "pair $h failed: $e")
                        last = e
                    }
                }
                // Fallback: join the PC's offline Wi-Fi Direct network if the QR carried credentials.
                if (WifiDirect.valid(wdSsid, wdPass) && WifiDirect.isWifiEnabled(this@MainActivity)) {
                    runOnUiThread { toast("Trying Wi-Fi Direct…") }
                    WifiDirect.save(prefs, wdSsid, wdPass, wdBssid)
                    WifiDirect.resetCooldown()
                    if (WifiDirect.join(this@MainActivity, prefs, waitMs = 20_000) != null) {
                        try {
                            val h = WifiDirect.host
                            val resp = api.conn(h, "/pair", "POST", body, timeout = 5000).inputStream.bufferedReader().use { it.readText() }
                            return@runCatching h to JSONObject(resp).getString("token")
                        } catch (e: Exception) {
                            android.util.Log.w("pb", "pair Wi-Fi Direct failed: $e")
                            last = e
                        }
                    }
                }
                throw IOException("Couldn't reach PC (${hosts.joinToString(", ")}): ${last.message ?: last}")
            }
            runOnUiThread {
                pairing = false
                r.fold({ (h, token) ->
                    val savedHosts = (listOf(h) + qrHosts).filter { it != Links.USB }.distinct().joinToString(",")
                    prefs.edit().putString("fp", fp).putInt("port", port).putString("hosts", savedHosts).apply()
                    Vault.put(prefs, token)
                    WifiDirect.fromPairing(prefs, u)
                    toast("Paired")
                    host = h
                    stack.clear(); names.clear()
                    refresh()
                }) { e ->
                    host = null
                    val msg = e.message ?: "$e"
                    lastError = msg
                    toast(msg)
                    redrawHome()
                }
            }
        }
    }

    // ---------- finding the laptop ----------

    private fun findHost(): String {
        if (!on()) throw IOException("Bridge is off: no network activity.\nTurn it on in Settings.")
        host?.let { return it }
        val api = api()
        val mode = Links.mode(prefs)
        val vpn = WifiDirect.vpnOn(this)
        if (mode == "wifidirect" && !WifiDirect.isWifiEnabled(this)) {
            throw IOException("WIFI_OFF")
        }
        if (mode == "wifidirect" && vpn) {
            throw IOException("Tailscale is on: it blocks Wi-Fi Direct.\nTurn Tailscale off, or switch Link to Automatic.")
        }
        Links.candidates(prefs).firstOrNull {
            (it != WifiDirect.host || (!vpn || mode == "wifidirect")) && Links.answers(this, prefs, api, it, if (mode == "wifidirect") 30_000 else 12_000)
        }?.let { host = it; return it }
        if (mode != "auto") {
            if (mode == "wifidirect" && !WifiDirect.configured(prefs)) {
                throw IOException("Wi-Fi Direct wasn't included in pairing: pair again to use it.")
            }
            if (mode == "wifidirect" && WifiDirect.network != null) {
                throw IOException("Joined Wi-Fi Direct (${WifiDirect.ssid(prefs)}), but the PC did not answer on ${WifiDirect.host}. Check Windows Firewall on your PC.")
            }
            throw IOException(Links.lostMessage(mode, WifiDirect.ssid(prefs)))
        }
        val known = prefs.getString("hosts", "")!!.split(',').filter { it.isNotEmpty() }
        val h = discover() ?: scan() ?: throw IOException("PC not found on this network")
        prefs.edit().putString("hosts", (listOf(h) + known).distinct().joinToString(",")).apply()
        host = h
        return h
    }

    /** mDNS lookup of "pb-<fingerprint prefix>", the name the laptop daemon advertises. */
    private fun discover(): String? {
        val nsd = getSystemService(NSD_SERVICE) as NsdManager
        val want = "pb-" + prefs.getString("fp", "")!!.take(8)
        val found = LinkedBlockingQueue<String>()
        val listener = object : NsdManager.DiscoveryListener {
            override fun onServiceFound(s: NsdServiceInfo) {
                if (!s.serviceName.equals(want, ignoreCase = true)) return
                nsd.resolveService(s, object : NsdManager.ResolveListener {
                    override fun onServiceResolved(r: NsdServiceInfo) { r.host?.hostAddress?.let { found.offer(it) } }
                    override fun onResolveFailed(r: NsdServiceInfo, code: Int) {}
                })
            }
            override fun onDiscoveryStarted(t: String) {}
            override fun onDiscoveryStopped(t: String) {}
            override fun onServiceLost(s: NsdServiceInfo) {}
            override fun onStartDiscoveryFailed(t: String, code: Int) {}
            override fun onStopDiscoveryFailed(t: String, code: Int) {}
        }
        nsd.discoverServices("_phonebridge._tcp", NsdManager.PROTOCOL_DNS_SD, listener)
        return try { found.poll(3, TimeUnit.SECONDS) } finally { runCatching { nsd.stopServiceDiscovery(listener) } }
    }

    /**
     * Fallback for routers that drop multicast between Wi-Fi clients: try every address on the
     * phone's subnet. Only the paired laptop passes the certificate pin, so a wrong host can't answer.
     * shortcut: assumes a /24 network, widen if a network with a bigger subnet shows up.
     */
    private fun scan(): String? {
        // Every local network the phone is on: Wi-Fi, its own hotspot, Wi-Fi Direct. Not mobile data.
        val mine = NetworkInterface.getNetworkInterfaces().toList()
            .filter { it.isUp && !it.isLoopback && !it.name.startsWith("rmnet") && !it.name.startsWith("ccmni") }
            .flatMap { it.inetAddresses.toList() }
            .filter { it is Inet4Address && it.isSiteLocalAddress }
            .map { it.hostAddress!! }
        if (mine.isEmpty()) return null
        val api = api()
        val pool = Executors.newFixedThreadPool(48)
        return try {
            pool.invokeAny(mine.flatMap { me ->
                val prefix = me.substringBeforeLast('.')
                (1..254).map { i -> Callable { "$prefix.$i".also { if (it in mine || !api.ping(it, 600)) throw IOException() } } }
            }, 20, TimeUnit.SECONDS)
        } catch (e: Exception) {
            null
        } finally {
            pool.shutdownNow()
        }
    }

    /** Which link carries the traffic: the phone interface whose subnet holds the laptop's address. */
    private fun route(h: String): String {
        if (h == Links.USB) return "USB cable"
        if (h == WifiDirect.host) return "Wi-Fi Direct"
        if (Links.isInternet(h)) return "Internet (Tailscale)"
        val target = runCatching { InetAddress.getByName(h) }.getOrNull() as? Inet4Address ?: return "Network"
        val name = NetworkInterface.getNetworkInterfaces().toList().firstOrNull { ni ->
            ni.interfaceAddresses.any { ia -> ia.address is Inet4Address && sameSubnet(ia.address, target, ia.networkPrefixLength.toInt()) }
        }?.name ?: return "Network"
        // shortcut: interface names are vendor-specific (wlan0 = Wi-Fi client on most phones); revisit if a label looks wrong.
        return when {
            name.startsWith("p2p") -> "Wi-Fi Direct"
            name == "wlan0" -> "Wi-Fi network"
            name.startsWith("ap") || name.startsWith("swlan") || name.startsWith("wlan") -> "Phone hotspot"
            name.startsWith("bt") -> "Bluetooth"
            name.startsWith("rmnet") || name.startsWith("ccmni") -> "Mobile data"
            else -> "Network ($name)"
        }
    }

    private fun sameSubnet(a: InetAddress, b: InetAddress, prefix: Int): Boolean {
        val x = a.address
        val y = b.address
        for (bit in 0 until prefix) {
            val m = 0x80 ushr (bit % 8)
            if ((x[bit / 8].toInt() and m) != (y[bit / 8].toInt() and m)) return false
        }
        return true
    }

    private fun tlsLabel() = when (cipher) {
        "TLS_AES_128_GCM_SHA256" -> "TLS 1.3 AES-128-GCM"
        "TLS_AES_256_GCM_SHA384" -> "TLS 1.3 AES-256-GCM"
        "TLS_CHACHA20_POLY1305_SHA256" -> "TLS 1.3 ChaCha20"
        else -> cipher
    }

    // ---------- browsing ----------

    private fun load() {
        val path = stack.lastOrNull()
        filter = ""
        title.text = "Connecting…"
        bg({
            val q = if (path == null) "/roots" else "/list?path=" + enc(path)
            val h = findHost()
            val arr = JSONArray(api().get(h, q))
            (0 until arr.length()).map { arr.getJSONObject(it) } to route(h)
        }) { (e, r) ->
            title.text = here()
            showRoute(r)
            show(e)
        }
    }

    private fun showRoute(r: String) {
        lastError = null
        redrawHome()
        status.text ="Encrypted: $r · ${tlsLabel()} · PC key verified" + if (Links.mode(prefs) != "auto") " · ${Links.label(Links.mode(prefs))}" else ""
    }

    // ---------- link watcher (policy in Links) ----------

    private val ui = android.os.Handler(android.os.Looper.getMainLooper())
    private var upgradeHits = 0
    private val checking = java.util.concurrent.atomic.AtomicBoolean(false)
    private val watch = object : Runnable {
        override fun run() {
            ui.postDelayed(this, Links.CHECK_MS)
            if (!paired() || !on() || busy || !checking.compareAndSet(false, true)) return
            val cur = host
            io.execute { try { check(cur) } finally { checking.set(false) } }
        }
    }

    /** One watcher step, off the UI thread. Only cheap pings to known links: no network scan here. */
    private fun check(cur: String?) {
        val api = api()
        if (cur == null) { // lost: keep trying the allowed links (a pinned link waits for itself only)
            Links.candidates(prefs).firstOrNull { api.ping(it) }?.let { h -> host = h; runOnUiThread { showRoute(route(h)) } }
            return
        }
        val up = Links.better(prefs, cur).firstOrNull { api.ping(it) }
        upgradeHits = if (up != null) upgradeHits + 1 else 0
        if (up != null && upgradeHits >= Links.UPGRADE_AFTER) {
            upgradeHits = 0
            host = up
            runOnUiThread { showRoute(route(up)); toast("Switched to the " + Links.name(up)) }
            return
        }
        if (api.ping(cur) || host != cur) return
        host = null // current link gone: drop it at once and take the next one that answers
        val next = Links.candidates(prefs).firstOrNull { api.ping(it) }
        host = next
        runOnUiThread { if (next != null) showRoute(route(next)) else { status.text = Links.lostMessage(Links.mode(prefs)); redrawHome() } }
    }

    private fun isImage(e: JSONObject) = !e.getBoolean("dir") &&
        e.getString("name").substringAfterLast('.', "").lowercase() in setOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif")

    private fun isVideo(e: JSONObject) = !e.getBoolean("dir") &&
        e.getString("name").substringAfterLast('.', "").lowercase() in setOf("mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "3gp")

    /** Folders first, then the chosen sort; [filter] narrows by name. */
    private fun show(e: List<JSONObject>) {
        all = e
        picked.clear(); dragging = false
        empty.text = if (filter.isEmpty()) "This folder is empty" else "Nothing named \"$filter\" here"
        val f = filter.lowercase()
        val by: Comparator<JSONObject> = when (prefs.getString("sort", "name")) {
            "date" -> compareByDescending { it.optLong("modified") }
            "size" -> compareByDescending { it.optLong("size") }
            else -> compareBy { it.getString("name").lowercase() }
        }
        entries = e.filter { f.isEmpty() || f in it.getString("name").lowercase() }
            .sortedWith(compareByDescending<JSONObject> { it.getBoolean("dir") }.then(by))
        gallery = entries.any { isImage(it) || isVideo(it) }
        grid.numColumns = if (gallery) 3 else 1
        grid.adapter = Adapter()
        setPicked(emptySet())
        showCrumbs()
    }

    /** "Laptop › Documents › Work": each part jumps back to that folder. */
    private fun showCrumbs() {
        crumbs.removeAllViews()
        val parts = listOf("PC") + names
        parts.forEachIndexed { k, n ->
            if (k > 0) crumbs.addView(icon(R.drawable.ic_chevron, col(R.color.sub), 16))
            val last = k == parts.size - 1
            crumbs.addView(monoLabel(n, 12.5f, col(if (last) R.color.accent else R.color.sub), bold = last).apply {
                setPadding(dp(8), dp(6), dp(8), dp(6))
                background = pressable(rounded(0, 12))
                if (!last) setOnClickListener { while (stack.size > k) { stack.removeAt(stack.size - 1); names.removeAt(names.size - 1) }; load() }
            })
        }
        crumbs.post { (crumbs.parent as? android.widget.HorizontalScrollView)?.fullScroll(View.FOCUS_RIGHT) }
    }

    private fun pickedEntries() = picked.map { entries[it] }

    private fun setPicked(s: Set<Int>) {
        picked.clear(); picked.addAll(s)
        val on = picked.isNotEmpty()
        barNormal.visibility = if (on) View.GONE else View.VISIBLE
        barSelect.visibility = if (on) View.VISIBLE else View.GONE
        actions.visibility = if (on) View.VISIBLE else View.GONE
        val anyRo = pickedEntries().any { it.optBoolean("readOnly", false) }
        delBtn.visibility = if (stack.isNotEmpty() && !anyRo) View.VISIBLE else View.GONE // shared roots and read-only folders can't be deleted
        selTitle.text = "${picked.size} selected"
        (grid.adapter as? BaseAdapter)?.notifyDataSetChanged()
    }

    /** After a long-press, dragging over items selects everything between the first and the one under the finger. */
    private fun dragTouch(ev: MotionEvent): Boolean {
        if (!dragging) return false
        when (ev.actionMasked) {
            MotionEvent.ACTION_MOVE -> {
                val p = grid.pointToPosition(ev.x.toInt(), ev.y.toInt())
                if (p != android.widget.AdapterView.INVALID_POSITION) setPicked(base + (minOf(anchor, p)..maxOf(anchor, p)))
                // shortcut: scrolls only while the finger moves near an edge, not while it rests there.
                val edge = dp(80)
                if (ev.y < edge) grid.smoothScrollBy(-dp(40), 50) else if (ev.y > grid.height - edge) grid.smoothScrollBy(dp(40), 50)
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> dragging = false
        }
        return false
    }

    /** A bottom-bar button: icon over a short label. */
    private fun action(res: Int, text: String, color: Int, onClick: () -> Unit) = vbox().apply {
        gravity = android.view.Gravity.CENTER
        minimumHeight = dp(56)
        background = pressable(rounded(0, 20))
        addView(icon(res, color).apply { (layoutParams as LinearLayout.LayoutParams).gravity = android.view.Gravity.CENTER_HORIZONTAL })
        addView(label(text, 12f, color, bold = true).apply { gravity = android.view.Gravity.CENTER; setPadding(0, dp(4), 0, 0) })
        setOnClickListener { onClick() }
    }

    /** Icon and its colour for a file type, like the phone's Files app. */
    private fun kind(e: JSONObject): Pair<Int, Int> {
        if (e.getBoolean("dir")) return R.drawable.ic_folder to col(R.color.accent)
        if (isImage(e)) return R.drawable.ic_image to 0xFF2E9D5B.toInt()
        if (isVideo(e)) return R.drawable.ic_video to 0xFFE5484D.toInt()
        return when (e.getString("name").substringAfterLast('.', "").lowercase()) {
            "mp3", "wav", "flac", "m4a", "ogg", "aac", "opus" -> R.drawable.ic_audio to 0xFFF08A24.toInt()
            "zip", "rar", "7z", "tar", "gz", "apk" -> R.drawable.ic_archive to 0xFF8E5BD9.toInt()
            "pdf", "doc", "docx", "txt", "md", "xls", "xlsx", "ppt", "pptx", "csv", "rtf", "odt" -> R.drawable.ic_doc to 0xFF2F7DE1.toInt()
            else -> R.drawable.ic_file to col(R.color.sub)
        }
    }

    private fun subtitle(e: JSONObject): String {
        val t = e.optLong("modified")
        val date = if (t > 0) android.text.format.DateUtils.formatDateTime(this, t * 1000,
            android.text.format.DateUtils.FORMAT_SHOW_DATE or android.text.format.DateUtils.FORMAT_ABBREV_MONTH or android.text.format.DateUtils.FORMAT_SHOW_TIME) else ""
        val ro = if (e.optBoolean("readOnly", false) && stack.isEmpty()) "Read-only" else ""
        if (e.getBoolean("dir")) return listOf(ro, date).filter { it.isNotEmpty() }.joinToString("  ·  ")
        val size = Formatter.formatShortFileSize(this, e.getLong("size"))
        return if (date.isEmpty()) size else "$date  ·  $size"
    }

    private inner class Adapter : BaseAdapter() {
        private val cell = (resources.displayMetrics.widthPixels - dp(24) - dp(12)) / 3
        override fun getCount() = entries.size
        override fun getItem(i: Int) = entries[i]
        override fun getItemId(i: Int) = i.toLong()
        override fun getViewTypeCount() = 2
        override fun getItemViewType(i: Int) = if (gallery) 1 else 0

        override fun getView(i: Int, old: View?, parent: ViewGroup): View {
            val e = entries[i]
            val ctx = this@MainActivity
            val (ic, tint) = kind(e)
            val sel = i in picked
            val path = e.getString("path")
            val media = isImage(e) || isVideo(e)
            if (!gallery) {
                // Row: coloured type tile (or a thumbnail), name, date · size, and a check circle while selecting.
                val row = old as? LinearLayout ?: LinearLayout(ctx).apply {
                    gravity = android.view.Gravity.CENTER_VERTICAL
                    minimumHeight = dp(68)
                    setPadding(dp(10), dp(8), dp(12), dp(8))
                    addView(android.widget.FrameLayout(ctx).apply {
                        clipToOutline = true
                        addView(ImageView(ctx).apply { scaleType = ImageView.ScaleType.CENTER }, android.widget.FrameLayout.LayoutParams(MATCH, MATCH))
                        addView(ImageView(ctx).apply { scaleType = ImageView.ScaleType.CENTER_CROP }, android.widget.FrameLayout.LayoutParams(MATCH, MATCH))
                    }, lp(dp(48), dp(48)))
                    addView(vbox().apply {
                        setPadding(dp(14), 0, dp(8), 0)
                        addView(label("", 16f).apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.MIDDLE })
                        addView(label("", 13f, col(R.color.sub)).apply { maxLines = 1; setPadding(0, dp(2), 0, 0) })
                    }, lp(0, WRAP, 1f))
                    addView(ImageView(ctx), lp(dp(24), dp(24)))
                }
                row.background = if (sel) rounded(col(R.color.accent_soft), 16, strokeColor = col(R.color.accent)) else pressable(rounded(0, 16))
                val tile = row.getChildAt(0) as ViewGroup
                tile.background = rounded((tint and 0x00FFFFFF) or 0x26000000, 12)
                (tile.getChildAt(0) as ImageView).apply { setImageResource(ic); imageTintList = android.content.res.ColorStateList.valueOf(tint) }
                val thumb = tile.getChildAt(1) as ImageView
                thumb.tag = path
                thumb.setImageBitmap(if (media) thumbs.get(path) else null)
                if (media && thumbs.get(path) == null) loadThumb(path, thumb)
                val texts = row.getChildAt(1) as LinearLayout
                (texts.getChildAt(0) as TextView).text = e.getString("name")
                (texts.getChildAt(1) as TextView).text = subtitle(e)
                (row.getChildAt(2) as ImageView).apply { check(this, sel) }
                return row
            }
            // Gallery cell: rounded square thumbnail, play badge on videos, check circle while selecting.
            val box = old as? LinearLayout ?: LinearLayout(ctx).apply {
                orientation = LinearLayout.VERTICAL
                addView(android.widget.FrameLayout(ctx).apply {
                    clipToOutline = true
                    addView(ImageView(ctx).apply { scaleType = ImageView.ScaleType.CENTER }, android.widget.FrameLayout.LayoutParams(MATCH, MATCH))
                    addView(ImageView(ctx).apply { scaleType = ImageView.ScaleType.CENTER_CROP }, android.widget.FrameLayout.LayoutParams(MATCH, MATCH))
                    addView(ImageView(ctx).apply {
                        setImageResource(R.drawable.ic_play); imageTintList = android.content.res.ColorStateList.valueOf(Color.WHITE)
                        background = rounded(0x66000000, 14); setPadding(dp(4), dp(4), dp(4), dp(4))
                    }, android.widget.FrameLayout.LayoutParams(dp(28), dp(28), android.view.Gravity.BOTTOM or android.view.Gravity.START).apply { setMargins(dp(6), 0, 0, dp(6)) })
                    addView(ImageView(ctx), android.widget.FrameLayout.LayoutParams(dp(26), dp(26), android.view.Gravity.TOP or android.view.Gravity.END).apply { setMargins(0, dp(6), dp(6), 0) })
                }, LinearLayout.LayoutParams(MATCH, cell))
                addView(label("", 12f).apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.MIDDLE; setPadding(dp(2), dp(4), dp(2), dp(4)) })
            }
            val tile = box.getChildAt(0) as ViewGroup
            tile.background = rounded((tint and 0x00FFFFFF) or 0x26000000, 14)
            (tile.getChildAt(0) as ImageView).apply { setImageResource(ic); imageTintList = android.content.res.ColorStateList.valueOf(tint) }
            val img = tile.getChildAt(1) as ImageView
            img.tag = path
            img.setImageBitmap(if (media) thumbs.get(path) else null)
            if (media && thumbs.get(path) == null) loadThumb(path, img)
            tile.getChildAt(2).visibility = if (isVideo(e)) View.VISIBLE else View.GONE
            (tile.getChildAt(3) as ImageView).apply { check(this, sel); if (sel) background = rounded(Color.WHITE, 13) else background = null }
            val k = if (sel) 0.86f else 1f // picked pictures shrink a little, like the gallery
            tile.scaleX = k; tile.scaleY = k
            (box.getChildAt(1) as TextView).text = e.getString("name")
            return box
        }

        private fun check(v: ImageView, sel: Boolean) {
            v.visibility = if (picked.isEmpty()) View.GONE else View.VISIBLE
            v.setImageResource(if (sel) R.drawable.ic_checked else R.drawable.ic_unchecked)
            v.imageTintList = android.content.res.ColorStateList.valueOf(col(if (sel) R.color.accent else R.color.sub))
        }
    }

    private fun loadThumb(path: String, img: ImageView) = imgPool.execute {
        val h = host ?: return@execute
        val b = runCatching { api().conn(h, "/thumb?path=" + enc(path)).inputStream.use { BitmapFactory.decodeStream(it) } }.getOrNull()
            ?: return@execute
        thumbs.put(path, b)
        runOnUiThread { if (img.tag == path) img.setImageBitmap(b) }
    }

    /** Set by tapping the title during a transfer; the copy loop stops at the next block. */
    @Volatile private var busy = false
    @Volatile private var cancelled = false

    /**
     * Downloads a laptop file into [out], showing progress in the title about four times a second.
     * If the link drops mid-file it reconnects and continues from the last byte (HTTP Range), up to 3 times.
     */
    private fun download(first: javax.net.ssl.HttpsURLConnection, path: String, out: java.io.OutputStream, label: String) {
        val total = first.contentLengthLong
        val buf = ByteArray(64 * 1024)
        var done = 0L
        var last = 0L
        var c = first
        var retries = 0
        busy = true; cancelled = false
        try {
            while (true) {
                try {
                    c.inputStream.use { inp ->
                        while (true) {
                            if (cancelled) throw IOException("Cancelled")
                            val n = inp.read(buf)
                            if (n < 0) break
                            out.write(buf, 0, n)
                            done += n
                            val now = android.os.SystemClock.uptimeMillis()
                            if (now - last > 250) {
                                last = now
                                val pct = if (total > 0) "${done * 100 / total}% · " else ""
                                val txt = "$label… $pct${Formatter.formatShortFileSize(this, done)} (tap to cancel)"
                                runOnUiThread { title.text = txt }
                            }
                        }
                    }
                    if (total > 0 && done < total) throw IOException("Connection ended early")
                    return
                } catch (e: IOException) {
                    if (cancelled || total <= 0 || ++retries > 3) throw e
                    runOnUiThread { title.text = "$label… reconnecting" }
                    Thread.sleep(1000L * retries)
                    host = null
                    c = api().conn(findHost(), "/file?path=" + enc(path), from = done)
                }
            }
        } finally {
            busy = false
        }
    }

    private fun safe(name: String) = name
        .replace('/', '_').replace('\\', '_')
        .filter { !it.isISOControl() }
        .trim()
        .let { if (it.isEmpty() || it == "." || it == "..") "file" else it }

    /** Tap: open a folder, view a picture in the app, or hand any other file to a viewer app. */
    private fun tap(i: Int) {
        val e = entries[i]
        if (e.getBoolean("dir")) { stack.add(e.getString("path")); names.add(e.getString("name")); load(); return }
        if (isImage(e)) { viewer(e); return }
        val name = safe(e.getString("name"))
        toast("Opening $name…")
        bg({
            val c = api().conn(findHost(), "/file?path=" + enc(e.getString("path")))
            val mime = c.contentType?.substringBefore(';')?.trim() ?: "application/octet-stream"
            val dir = File(cacheDir, "open").apply { mkdirs(); listFiles()?.forEach { it.delete() } }
            val f = File(dir, name)
            f.outputStream().use { download(c, e.getString("path"), it, "Opening $name") }
            FileProvider.getUriForFile(this, "$packageName.files", f) to mime
        }) { (uri, mime) ->
            val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            startActivity(Intent.createChooser(view, name))
            title.text = here()
        }
    }

    // ---------- picture viewer ----------

    /** Full-screen viewer: swipe left/right for the next picture in this folder, swipe down or tap to close. */
    private fun viewer(start: JSONObject) {
        val pics = entries.filter { isImage(it) }
        var idx = pics.indexOf(start)
        val iv = ImageView(this).apply { setBackgroundColor(Color.BLACK); scaleType = ImageView.ScaleType.FIT_CENTER }
        val d = Dialog(this, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
        d.setContentView(iv)
        fun showPic() {
            val path = pics[idx].getString("path")
            iv.tag = path
            iv.setImageBitmap(thumbs.get(path)) // instant blurry preview while the full picture loads
            imgPool.execute {
                val b = runCatching { fullImage(path) }.getOrNull()
                runOnUiThread { if (iv.tag == path && b != null) iv.setImageBitmap(b) }
            }
        }
        // Zoom is the view's own scale/translation: pinch to zoom, drag to pan, double-tap to toggle.
        fun zoom(s: Float) {
            iv.scaleX = s.coerceIn(1f, 6f); iv.scaleY = iv.scaleX
            if (iv.scaleX == 1f) { iv.translationX = 0f; iv.translationY = 0f }
        }
        val sgd = android.view.ScaleGestureDetector(this, object : android.view.ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScale(g: android.view.ScaleGestureDetector): Boolean { zoom(iv.scaleX * g.scaleFactor); return true }
        })
        val gd = GestureDetector(this, object : GestureDetector.SimpleOnGestureListener() {
            override fun onDown(e: MotionEvent) = true
            override fun onSingleTapConfirmed(e: MotionEvent): Boolean { if (iv.scaleX == 1f) d.dismiss(); return true }
            override fun onDoubleTap(e: MotionEvent): Boolean { zoom(if (iv.scaleX > 1f) 1f else 2.5f); return true }
            override fun onScroll(e1: MotionEvent?, e2: MotionEvent, dx: Float, dy: Float): Boolean {
                if (iv.scaleX > 1f) { iv.translationX -= dx; iv.translationY -= dy }
                return true
            }
            override fun onFling(e1: MotionEvent?, e2: MotionEvent, vx: Float, vy: Float): Boolean {
                if (iv.scaleX > 1f || sgd.isInProgress) return true // zoomed in: flings pan, they don't change picture
                if (abs(vy) > abs(vx)) { if (vy > 0) d.dismiss(); return true }
                val next = (idx + if (vx < 0) 1 else -1).coerceIn(0, pics.size - 1)
                if (next != idx) { idx = next; zoom(1f); showPic() }
                return true
            }
        })
        iv.setOnTouchListener { _, ev -> sgd.onTouchEvent(ev); gd.onTouchEvent(ev); true }
        showPic()
        d.show()
    }

    /** Downloads a picture and decodes it at about screen size, upright per its EXIF orientation. */
    private fun fullImage(path: String): Bitmap? {
        val bytes = api().conn(findHost(), "/file?path=" + enc(path)).inputStream.use { it.readBytes() }
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        val max = maxOf(resources.displayMetrics.widthPixels, resources.displayMetrics.heightPixels)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= max) sample *= 2
        val b = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
        val deg = when (runCatching { ExifInterface(bytes.inputStream()).getAttributeInt(ExifInterface.TAG_ORIENTATION, 1) }.getOrDefault(1)) {
            ExifInterface.ORIENTATION_ROTATE_90 -> 90f
            ExifInterface.ORIENTATION_ROTATE_180 -> 180f
            ExifInterface.ORIENTATION_ROTATE_270 -> 270f
            else -> 0f
        }
        return if (deg == 0f) b else Bitmap.createBitmap(b, 0, 0, b.width, b.height, Matrix().apply { postRotate(deg) }, true)
    }

    // ---------- long-press actions ----------

    private fun save(sel: List<JSONObject>) {
        toast("Saving ${sel.size} item(s)…")
        bg({
            sel.sumOf { e ->
                val name = safe(e.getString("name"))
                if (e.getBoolean("dir")) saveTree(e.getString("path"), "Download/$name") else { saveFile(e.getString("path"), name, "Download"); 1 }
            }
        }) { n ->
            toast("Saved $n file(s) to Downloads")
            title.text = here()
        }
    }

    /** Copies a laptop folder into Downloads/<folder>/…, keeping its sub-folders. Returns the file count. */
    private fun saveTree(path: String, rel: String): Int {
        val arr = JSONArray(api().get(findHost(), "/list?path=" + enc(path)))
        var n = 0
        for (i in 0 until arr.length()) {
            val c = arr.getJSONObject(i)
            val nm = safe(c.getString("name"))
            n += if (c.getBoolean("dir")) saveTree(c.getString("path"), "$rel/$nm") else { saveFile(c.getString("path"), nm, rel); 1 }
        }
        return n
    }

    private fun saveFile(path: String, name: String, rel: String) {
        val c = api().conn(findHost(), "/file?path=" + enc(path))
        val v = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            put(MediaStore.Downloads.MIME_TYPE, c.contentType?.substringBefore(';')?.trim() ?: "application/octet-stream")
            put(MediaStore.Downloads.RELATIVE_PATH, rel)
            put(MediaStore.Downloads.IS_PENDING, 1)
        }
        val u = contentResolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, v) ?: throw IOException("Cannot write to Downloads")
        try {
            contentResolver.openOutputStream(u)!!.use { download(c, path, it, "Saving $name") }
        } catch (ex: Exception) {
            contentResolver.delete(u, null, null) // no half-written file left behind
            throw ex
        }
        contentResolver.update(u, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
    }

    private fun delete(sel: List<JSONObject>) {
        val what = if (sel.size == 1) "\"${sel[0].getString("name")}\"" else "${sel.size} items"
        AlertDialog.Builder(this).setMessage("Move $what to the PC's Recycle Bin?")
            .setPositiveButton("Delete") { _, _ ->
                bg({ sel.forEach { e -> api().post(findHost(), "/delete", JSONObject().put("path", e.getString("path")).toString()) } }) {
                    toast("Moved to Recycle Bin")
                    load()
                }
            }.setNegativeButton("Cancel", null).show()
    }
}
