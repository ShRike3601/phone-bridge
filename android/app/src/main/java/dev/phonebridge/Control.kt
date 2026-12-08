package dev.phonebridge

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.media.AudioManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.View
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction

/**
 * Lets the laptop's viewer window drive the phone: mouse → touch gestures, keyboard → text in the
 * focused field, a few keys → Back/Home/Recents. Acts only on lines that arrive while a screen share
 * is running ([ScreenService] relays them); it reads no screen content except the focused text field
 * it types into, and keeps nothing.
 *
 * Lines (x, y are 0..1 of the screen): `down x y`, `move x y`, `up x y`, `scroll x y dy`,
 * `key back|home|recents|notifications|enter|backspace|delete|left|right|up|down|shift-left|shift-right|
 * shift-up|shift-down|tab|selectall|copy|cut|volup|voldown`, `text <chars>`.
 */
class Control : AccessibilityService() {
    override fun onServiceConnected() { me = this }
    override fun onUnbind(intent: android.content.Intent?): Boolean { me = null; return false }
    override fun onAccessibilityEvent(e: AccessibilityEvent?) {}
    override fun onInterrupt() {}

    private val main = Handler(Looper.getMainLooper())

    // A drag is one stroke the laptop keeps extending (continueStroke) while the mouse moves, so the
    // phone follows the mouse live. One piece is in flight at a time; points that arrive meanwhile go
    // into the next piece. Everything runs on the main thread, where the gesture callbacks arrive.
    private var stroke: GestureDescription.StrokeDescription? = null
    private var busy = false
    private var ending = false
    private val pending = ArrayDeque<Pair<Float, Float>>()
    private var last = Pair(0f, 0f)
    private var lastAt = 0L

    fun handle(line: String) { main.post { run(line) } }

    private fun run(line: String) {
        val p = line.split(' ', limit = 2)
        val arg = p.getOrElse(1) { "" }
        when (p[0]) {
            "down" -> {
                reset()
                last = xy(arg); lastAt = SystemClock.uptimeMillis()
                send(GestureDescription.StrokeDescription(Path().apply { moveTo(last.first, last.second) }, 0, 1, true))
            }
            "move" -> if (stroke != null) { pending += xy(arg); pump() }
            "up" -> if (stroke != null) { pending += xy(arg); ending = true; pump() }
            "scroll" -> {
                val (x, y, dy) = arg.split(' ').map { it.toFloat() }
                val to = (y - dy).coerceIn(0.02f, 0.98f)
                reset()
                val a = px(x, y); val b = px(x, to)
                dispatchGesture(GestureDescription.Builder().addStroke(GestureDescription.StrokeDescription(
                    Path().apply { moveTo(a.first, a.second); lineTo(b.first, b.second) }, 0, 250)).build(), null, null)
            }
            "key" -> key(arg)
            "text" -> type(arg)
        }
    }

    /** Sends the points gathered since the last piece, once the piece before has finished. */
    private fun pump() {
        val prev = stroke ?: return
        if (busy || (pending.isEmpty() && !ending)) return
        val g = Path().apply { moveTo(last.first, last.second); pending.forEach { lineTo(it.first, it.second) } }
        last = pending.lastOrNull() ?: last
        pending.clear()
        val now = SystemClock.uptimeMillis()
        val ms = (now - lastAt).coerceIn(1, 100) // real pace, capped so the finger never lags far behind
        lastAt = now
        send(prev.continueStroke(g, 0, ms, !ending))
    }

    private fun send(s: GestureDescription.StrokeDescription) {
        stroke = s; busy = true
        dispatchGesture(GestureDescription.Builder().addStroke(s).build(), object : GestureResultCallback() {
            override fun onCompleted(d: GestureDescription?) { if (stroke !== s) return; busy = false; if (s.willContinue()) pump() else reset() }
            override fun onCancelled(d: GestureDescription?) { if (stroke === s) reset() } // e.g. a Back key in between
        }, main)
    }

    private fun reset() { stroke = null; busy = false; ending = false; pending.clear() }

    private fun xy(a: String) = a.split(' ').let { px(it[0].toFloat(), it[1].toFloat()) }

    private fun px(x: Float, y: Float): Pair<Float, Float> {
        val b = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        return Pair(x.coerceIn(0f, 1f) * (b.width() - 1), y.coerceIn(0f, 1f) * (b.height() - 1))
    }

    private fun key(k: String) {
        when (k) {
            "back" -> performGlobalAction(GLOBAL_ACTION_BACK)
            "home" -> performGlobalAction(GLOBAL_ACTION_HOME)
            "recents" -> performGlobalAction(GLOBAL_ACTION_RECENTS)
            "notifications" -> performGlobalAction(GLOBAL_ACTION_NOTIFICATIONS)
            "enter" -> field()?.performAction(AccessibilityAction.ACTION_IME_ENTER.id)
            "backspace" -> edit { t, s, e -> if (s != e) Triple(t.removeRange(s, e), s, s) else if (s > 0) Triple(t.removeRange(s - 1, s), s - 1, s - 1) else null }
            "delete" -> edit { t, s, e -> if (s != e) Triple(t.removeRange(s, e), s, s) else if (e < t.length) Triple(t.removeRange(s, s + 1), s, s) else null }
            "left" -> edit { t, s, _ -> Triple(t, maxOf(0, s - 1), maxOf(0, s - 1)) }
            "right" -> edit { t, _, e -> Triple(t, minOf(t.length, e + 1), minOf(t.length, e + 1)) }
            "up", "down", "shift-up", "shift-down", "shift-left", "shift-right" -> field()?.let { n ->
                val line = "up" in k || "down" in k
                n.performAction(
                    if (k.endsWith("up") || k.endsWith("left")) AccessibilityNodeInfo.ACTION_PREVIOUS_AT_MOVEMENT_GRANULARITY else AccessibilityNodeInfo.ACTION_NEXT_AT_MOVEMENT_GRANULARITY,
                    Bundle().apply {
                        putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_MOVEMENT_GRANULARITY_INT,
                            if (line) AccessibilityNodeInfo.MOVEMENT_GRANULARITY_LINE else AccessibilityNodeInfo.MOVEMENT_GRANULARITY_CHARACTER)
                        putBoolean(AccessibilityNodeInfo.ACTION_ARGUMENT_EXTEND_SELECTION_BOOLEAN, k.startsWith("shift"))
                    })
            }
            "tab" -> field()?.focusSearch(View.FOCUS_FORWARD)?.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
            "selectall" -> edit { t, _, _ -> Triple(t, 0, t.length) }
            "copy" -> field()?.performAction(AccessibilityNodeInfo.ACTION_COPY)
            "cut" -> field()?.performAction(AccessibilityNodeInfo.ACTION_CUT)
            "volup", "voldown" -> getSystemService(AudioManager::class.java).adjustStreamVolume(AudioManager.STREAM_MUSIC,
                if (k == "volup") AudioManager.ADJUST_RAISE else AudioManager.ADJUST_LOWER, AudioManager.FLAG_SHOW_UI)
        }
    }

    private fun type(s: String) = edit { t, a, b -> Triple(t.replaceRange(a, b, s), a + s.length, a + s.length) }

    private fun field(): AccessibilityNodeInfo? = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)?.takeIf { it.isEditable }

    /** Rewrites the focused field: (text, selection start, end) → new (text, cursor start, end), or null for no change. */
    private fun edit(f: (String, Int, Int) -> Triple<String, Int, Int>?) {
        val n = field() ?: return
        n.refresh() // the system caches node text; keys typed fast would each see the old value
        // shortcut: a password field hides its text from accessibility, so typing replaces what is there.
        val t = if (n.isShowingHintText || n.isPassword) "" else n.text?.toString() ?: ""
        val s = n.textSelectionStart.takeIf { it in 0..t.length } ?: t.length
        val e = n.textSelectionEnd.takeIf { it in s..t.length } ?: s
        val (nt, ns, ne) = f(t, s, e) ?: return
        if (nt != t) n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, nt) })
        n.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, Bundle().apply {
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, ns)
            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, ne)
        })
    }

    companion object {
        @Volatile var me: Control? = null
        val on get() = me != null
    }
}
