package dev.phonebridge

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView

/** Tiny view-building kit for the code-built screens (no XML layouts). Colors follow system dark mode via values-night. */
fun Context.dp(v: Int) = (v * resources.displayMetrics.density).toInt()
fun Context.col(id: Int) = getColor(id)
val MEDIUM: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)

fun Context.rounded(color: Int, radius: Int) = GradientDrawable().apply { setColor(color); cornerRadius = dp(radius).toFloat() }

/** A background with the touch ripple; [shape] null = plain rectangle (rows inside a clipped card). */
fun Context.pressable(shape: Drawable?): Drawable {
    val mask = shape ?: GradientDrawable().apply { setColor(0xFFFFFFFF.toInt()) }
    return RippleDrawable(ColorStateList.valueOf(0x33888888), shape, mask)
}

fun Context.label(s: CharSequence, sp: Float, color: Int = col(R.color.text), bold: Boolean = false) = TextView(this).apply {
    text = s; textSize = sp; setTextColor(color)
    if (bold) typeface = MEDIUM
}

fun Context.icon(res: Int, color: Int, size: Int = 24) = ImageView(this).apply {
    setImageResource(res)
    imageTintList = ColorStateList.valueOf(color)
    layoutParams = LinearLayout.LayoutParams(dp(size), dp(size))
}

/** 48 dp round icon button with a description for TalkBack. */
fun Context.iconButton(res: Int, desc: String, onClick: () -> Unit) = ImageView(this).apply {
    setImageResource(res)
    imageTintList = ColorStateList.valueOf(col(R.color.text))
    scaleType = ImageView.ScaleType.CENTER
    contentDescription = desc
    background = RippleDrawable(ColorStateList.valueOf(0x33888888), null, null) // borderless
    layoutParams = LinearLayout.LayoutParams(dp(48), dp(48))
    setOnClickListener { onClick() }
}

/** Top bar: optional back arrow, a title that takes the free space, then action buttons. */
fun Context.topBar(title: View, back: (() -> Unit)?, vararg actions: View) = LinearLayout(this).apply {
    gravity = Gravity.CENTER_VERTICAL
    minimumHeight = dp(64)
    setPadding(dp(if (back == null) 20 else 4), dp(4), dp(8), dp(4))
    if (back != null) addView(iconButton(R.drawable.ic_back, "Back", back))
    addView(title, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
    actions.forEach { addView(it) }
}

fun Context.vbox(padH: Int = 0, padV: Int = 0) = LinearLayout(this).apply {
    orientation = LinearLayout.VERTICAL
    setPadding(dp(padH), dp(padV), dp(padH), dp(padV))
}

fun Context.card(color: Int = col(R.color.card), radius: Int = 20) = vbox().apply {
    background = rounded(color, radius)
    clipToOutline = true // keeps row ripples inside the rounded corners
}

/** Pill with an icon, e.g. "USB cable" or "Encrypted". */
fun Context.chip(res: Int, s: String, fg: Int, bg: Int) = LinearLayout(this).apply {
    gravity = Gravity.CENTER_VERTICAL
    background = rounded(bg, 16)
    setPadding(dp(10), dp(6), dp(12), dp(6))
    addView(icon(res, fg, 16))
    addView(label(s, 13f, fg, bold = true).apply { setPadding(dp(6), 0, 0, 0) })
}

fun lp(w: Int, h: Int, weight: Float = 0f) = LinearLayout.LayoutParams(w, h, weight)
const val MATCH = LinearLayout.LayoutParams.MATCH_PARENT
const val WRAP = LinearLayout.LayoutParams.WRAP_CONTENT

/** One settings/list row: title + optional subtitle, and something on the right (switch, chevron). */
fun Context.row(title: String, sub: String?, titleColor: Int = col(R.color.text), end: View? = null, onClick: () -> Unit) = LinearLayout(this).apply {
    gravity = Gravity.CENTER_VERTICAL
    minimumHeight = dp(64)
    setPadding(dp(20), dp(12), dp(16), dp(12))
    background = pressable(null)
    addView(vbox().apply {
        addView(label(title, 16f, titleColor, bold = true))
        if (sub != null) addView(label(sub, 13f, col(R.color.sub)).apply { setPadding(0, dp(2), 0, 0); ellipsize = TextUtils.TruncateAt.END })
    }, lp(0, WRAP, 1f))
    if (end != null) addView(end)
    setOnClickListener { onClick() }
}
