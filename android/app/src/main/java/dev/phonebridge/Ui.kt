package dev.phonebridge

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.PixelFormat
import android.graphics.RadialGradient
import android.graphics.Shader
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

/** View-building kit for the code-built screens (no XML layouts). Colors follow system dark mode via values-night. */
fun Context.dp(v: Int) = (v * resources.displayMetrics.density).toInt()
fun Context.col(id: Int) = getColor(id)

private var tfBodyLight: Typeface? = null
private var tfBodyReg: Typeface? = null
private var tfBodyBold: Typeface? = null
private var tfDisplayLight: Typeface? = null
private var tfDisplayBold: Typeface? = null
private var tfMonoReg: Typeface? = null
private var tfMonoBold: Typeface? = null

fun Context.bodyFont(bold: Boolean = false, light: Boolean = false): Typeface = when {
    bold -> tfBodyBold ?: resources.getFont(R.font.bricolage_extrabold).also { tfBodyBold = it }
    light -> tfBodyLight ?: resources.getFont(R.font.bricolage_extralight).also { tfBodyLight = it }
    else -> tfBodyReg ?: resources.getFont(R.font.bricolage_regular).also { tfBodyReg = it }
}

fun Context.displayFont(bold: Boolean = true): Typeface = when {
    bold -> tfDisplayBold ?: resources.getFont(R.font.fraunces_extrabold).also { tfDisplayBold = it }
    else -> tfDisplayLight ?: resources.getFont(R.font.fraunces_extralight).also { tfDisplayLight = it }
}

fun Context.monoFont(bold: Boolean = false): Typeface = when {
    bold -> tfMonoBold ?: resources.getFont(R.font.jetbrains_mono_extrabold).also { tfMonoBold = it }
    else -> tfMonoReg ?: resources.getFont(R.font.jetbrains_mono_regular).also { tfMonoReg = it }
}

fun Context.rounded(color: Int, radius: Int, strokeColor: Int = 0, strokeWidthDp: Int = 1) = GradientDrawable().apply {
    setColor(color)
    cornerRadius = dp(radius).toFloat()
    if (strokeColor != 0) setStroke(maxOf(1, dp(strokeWidthDp)), strokeColor)
}

/** Layered editorial screen backdrop: base tone + warm radial glow + subtle geometric hairline grid. */
fun Context.editorialBackdrop(): Drawable = object : Drawable() {
    private val base = col(R.color.bg)
    private val glow = col(R.color.accent_soft)
    private val gridPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = col(R.color.grid_line)
        strokeWidth = 1f
    }
    private val step = dp(28).toFloat()

    override fun draw(canvas: Canvas) {
        val b = bounds
        canvas.drawColor(base)
        val w = b.width().toFloat()
        val h = b.height().toFloat()
        if (w > 0f && h > 0f) {
            val gp = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                shader = RadialGradient(w * 0.92f, h * 0.05f, maxOf(w, h) * 0.68f, glow, Color.TRANSPARENT, Shader.TileMode.CLAMP)
            }
            canvas.drawRect(b, gp)
            var x = b.left.toFloat()
            while (x <= b.right) {
                canvas.drawLine(x, b.top.toFloat(), x, b.bottom.toFloat(), gridPaint)
                x += step
            }
            var y = b.top.toFloat()
            while (y <= b.bottom) {
                canvas.drawLine(b.left.toFloat(), y, b.right.toFloat(), y, gridPaint)
                y += step
            }
        }
    }

    override fun setAlpha(alpha: Int) {}
    override fun setColorFilter(cf: ColorFilter?) {}
    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.OPAQUE
}

/** Atmospheric hero card surface: deep charcoal base + vermilion radial aura + dot matrix + hairline border. */
fun Context.heroBackdrop(radius: Int = 24): Drawable = object : Drawable() {
    private val r = dp(radius).toFloat()
    private val bg = col(R.color.hero)
    private val glow = col(R.color.hero_glow)
    private val border = col(R.color.hero_line)
    private val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = 0x1CF5F1E8 }
    private val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        color = border
        strokeWidth = maxOf(1f, dp(1).toFloat())
    }
    private val step = dp(16).toFloat()

    override fun draw(canvas: Canvas) {
        val rect = android.graphics.RectF(bounds)
        val path = android.graphics.Path().apply { addRoundRect(rect, r, r, android.graphics.Path.Direction.CW) }
        val save = canvas.save()
        canvas.clipPath(path)
        canvas.drawColor(bg)
        val w = rect.width()
        val h = rect.height()
        if (w > 0f && h > 0f) {
            val aura = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                shader = RadialGradient(w * 0.94f, h * 0.12f, maxOf(w, h) * 0.72f, glow, Color.TRANSPARENT, Shader.TileMode.CLAMP)
            }
            canvas.drawRect(rect, aura)
            var y = step * 0.5f
            while (y < h) {
                var x = step * 0.5f
                while (x < w) {
                    canvas.drawCircle(x, y, 1.3f, dotPaint)
                    x += step
                }
                y += step
            }
        }
        canvas.restoreToCount(save)
        val inset = borderPaint.strokeWidth * 0.5f
        rect.inset(inset, inset)
        canvas.drawRoundRect(rect, r, r, borderPaint)
    }

    override fun setAlpha(alpha: Int) {}
    override fun setColorFilter(cf: ColorFilter?) {}
    @Deprecated("Deprecated in Java")
    override fun getOpacity() = PixelFormat.TRANSLUCENT
}

/** A background with the touch ripple; [shape] null = plain rectangle (rows inside a clipped card). */
fun Context.pressable(shape: Drawable?): Drawable {
    val mask = shape ?: GradientDrawable().apply { setColor(0xFFFFFFFF.toInt()) }
    return RippleDrawable(ColorStateList.valueOf(0x28D9381E), shape, mask)
}

fun Context.label(s: CharSequence, sp: Float, color: Int = col(R.color.text), bold: Boolean = false, light: Boolean = false) = TextView(this).apply {
    text = s; textSize = sp; setTextColor(color)
    typeface = bodyFont(bold = bold, light = light)
}

fun Context.displayLabel(s: CharSequence, sp: Float, color: Int = col(R.color.text), bold: Boolean = true) = TextView(this).apply {
    text = s; textSize = sp; setTextColor(color)
    typeface = displayFont(bold = bold)
    letterSpacing = -0.025f
}

fun Context.eyebrow(s: String, color: Int = col(R.color.accent)) = TextView(this).apply {
    text = s.uppercase()
    textSize = 11f
    setTextColor(color)
    typeface = monoFont(bold = true)
    letterSpacing = 0.12f
}

fun Context.monoLabel(s: CharSequence, sp: Float, color: Int = col(R.color.sub), bold: Boolean = false) = TextView(this).apply {
    text = s; textSize = sp; setTextColor(color)
    typeface = monoFont(bold = bold)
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
    background = RippleDrawable(ColorStateList.valueOf(0x28D9381E), null, null) // borderless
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

fun Context.card(color: Int = col(R.color.card), radius: Int = 18, border: Int = col(R.color.line)) = vbox().apply {
    background = rounded(color, radius, strokeColor = border)
    clipToOutline = true // keeps row ripples inside the rounded corners
}

/** Pill with an icon, e.g. "USB cable" or "Encrypted". */
fun Context.chip(res: Int, s: String, fg: Int, bg: Int, border: Int = 0) = LinearLayout(this).apply {
    gravity = Gravity.CENTER_VERTICAL
    background = rounded(bg, 99, strokeColor = border)
    setPadding(dp(10), dp(6), dp(12), dp(6))
    addView(icon(res, fg, 15))
    addView(monoLabel(s, 11.5f, fg, bold = true).apply { setPadding(dp(6), 0, 0, 0) })
}

fun lp(w: Int, h: Int, weight: Float = 0f) = LinearLayout.LayoutParams(w, h, weight)
const val MATCH = LinearLayout.LayoutParams.MATCH_PARENT
const val WRAP = LinearLayout.LayoutParams.WRAP_CONTENT

/** One settings/list row: title + optional subtitle, and something on the right (switch, chevron). */
fun Context.row(title: String, sub: String?, titleColor: Int = col(R.color.text), end: View? = null, onClick: () -> Unit) = LinearLayout(this).apply {
    gravity = Gravity.CENTER_VERTICAL
    minimumHeight = dp(64)
    setPadding(dp(20), dp(14), dp(16), dp(14))
    background = pressable(null)
    addView(vbox().apply {
        addView(label(title, 15.5f, titleColor, bold = true))
        if (sub != null) addView(label(sub, 13f, col(R.color.sub), light = true).apply { setPadding(0, dp(2), 0, 0); ellipsize = TextUtils.TruncateAt.END })
    }, lp(0, WRAP, 1f))
    if (end != null) addView(end)
    setOnClickListener { onClick() }
}

/** Single orchestrated entrance reveal for top-level views. */
fun View.revealStagger(index: Int) {
    alpha = 0f
    translationY = context.dp(14).toFloat()
    animate().alpha(1f).translationY(0f).setStartDelay((index * 45L)).setDuration(320L).start()
}
