package dev.phonebridge

import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** Landing screen: who we are connected to and how, "Open files", and the quick actions. Rebuilt on every state change (cheap). */
fun MainActivity.homeView(): View {
    val c = vbox(padH = 16, padV = 0)
    val title = label("Phone Bridge", 22f, bold = true)
    c.addView(topBar(title, null, iconButton(R.drawable.ic_settings, "Settings") { go("settings") }).apply { setPadding(dp(4), dp(4), 0, dp(4)) })
    c.addView(hero(), lp(MATCH, WRAP).apply { topMargin = dp(4) })

    if (paired()) {
        c.addView(LinearLayout(this).apply {
            gravity = Gravity.CENTER
            minimumHeight = dp(60)
            background = pressable(rounded(col(R.color.accent), 20))
            addView(icon(R.drawable.ic_folder, col(R.color.on_accent)))
            addView(label("Open files", 17f, col(R.color.on_accent), bold = true).apply { setPadding(dp(12), 0, 0, 0) })
            alpha = if (on()) 1f else 0.45f
            isEnabled = on()
            setOnClickListener { openFiles() }
        }, lp(MATCH, WRAP).apply { topMargin = dp(16) })

        c.addView(label("Quick actions", 15f, col(R.color.sub), bold = true).apply { setPadding(dp(4), dp(28), 0, dp(10)) })
        val sharing = ScreenService.active
        val mirror = prefs.getBoolean("mirror", false)
        val tiles = listOf(
            tile(if (sharing) R.drawable.ic_stop else R.drawable.ic_cast, if (sharing) "Stop sharing" else "Share screen",
                if (sharing) "Sharing now" else "Show this phone on the laptop", sharing) { toggleShare() },
            tile(R.drawable.ic_send, "Send clipboard", "Copy to the laptop") { sendClip() },
            tile(R.drawable.ic_paste, "Get laptop clipboard", "Paste it here") { getClip() },
            tile(R.drawable.ic_mouse, "Let laptop control", if (Control.on) "On" else "Mouse & keyboard", Control.on) { controlInfo() },
            tile(R.drawable.ic_notifications, "Mirror notifications", if (mirror) "On" else "Off", mirror) { toggleMirror() },
        )
        tiles.chunked(2).forEach { pair ->
            c.addView(LinearLayout(this).apply {
                pair.forEachIndexed { i, t -> addView(t, lp(0, MATCH, 1f).apply { if (i == 1) marginStart = dp(12) }) }
                if (pair.size == 1) addView(View(context), lp(0, MATCH, 1f).apply { marginStart = dp(12) })
            }, lp(MATCH, WRAP).apply { bottomMargin = dp(12) })
        }
    }
    c.addView(View(this), lp(MATCH, dp(16)))
    return ScrollView(this).apply { addView(c) }
}

private fun MainActivity.hero(): View {
    val name = prefs.getString("laptop", null)
    val h = host
    val heading: String
    val big: String
    var sub: String? = null
    var button: Pair<String, () -> Unit>? = null
    when {
        !paired() -> {
            heading = "Not paired yet"; big = "Pair with your laptop"
            sub = "On the laptop run  phone-bridge pair  and scan the QR it shows."
            button = "Scan pairing QR" to { scanQr() }
        }
        !on() -> {
            heading = "Bridge is off"; big = name ?: "Your laptop"
            sub = "No network activity while off."
            button = "Turn on" to { setOn(true) }
        }
        h != null -> { heading = "Connected to"; big = name ?: "your laptop" }
        lastError != null -> {
            heading = "Can't reach"; big = name ?: "your laptop"
            sub = lastError
            button = "Try again" to { connect() }
        }
        else -> {
            heading = "Looking for your laptop…"; big = name ?: "Your laptop"
            sub = if (Links.mode(prefs) == "auto") "Trying the USB cable, Wi-Fi and Tailscale." else Links.label(Links.mode(prefs))
        }
    }
    val card = card(col(R.color.hero), 28).apply { setPadding(dp(24), dp(24), dp(24), dp(24)) }
    card.addView(LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        addView(LinearLayout(context).apply {
            gravity = Gravity.CENTER
            background = rounded(col(R.color.accent), 20)
            addView(icon(R.drawable.ic_laptop, col(R.color.on_accent), 36))
            alpha = if (h != null || !paired()) 1f else 0.55f
        }, lp(dp(64), dp(64)))
        addView(vbox().apply {
            setPadding(dp(16), 0, 0, 0)
            addView(label(heading, 14f, col(R.color.sub)))
            addView(label(big, 22f, bold = true).apply { setPadding(0, dp(2), 0, 0) })
        }, lp(0, WRAP, 1f))
    })
    if (h != null && paired() && on()) {
        val linkIcon = when { h == Links.USB -> R.drawable.ic_usb; Links.isInternet(h) -> R.drawable.ic_globe; else -> R.drawable.ic_wifi }
        card.addView(LinearLayout(this).apply {
            addView(chip(linkIcon, Links.name(h), col(R.color.accent), col(R.color.card)))
            addView(chip(R.drawable.ic_lock, "Encrypted", col(R.color.good), col(R.color.good_bg)), lp(WRAP, WRAP).apply { marginStart = dp(8) })
        }, lp(WRAP, WRAP).apply { topMargin = dp(14) })
    }
    if (sub != null) card.addView(label(sub, 14f, col(R.color.sub)).apply { setPadding(0, dp(8), 0, 0) })
    button?.let { (text, act) ->
        card.addView(TextView(this).apply {
            this.text = text; textSize = 15f; typeface = MEDIUM; gravity = Gravity.CENTER
            setTextColor(col(R.color.on_accent))
            background = pressable(rounded(col(R.color.accent), 24))
            setPadding(dp(24), 0, dp(24), 0)
            setOnClickListener { act() }
        }, lp(WRAP, dp(48)).apply { topMargin = dp(16) })
    }
    return card
}

private fun MainActivity.tile(res: Int, title: String, sub: String, active: Boolean = false, onClick: () -> Unit) = vbox(16, 16).apply {
    minimumHeight = dp(116)
    background = pressable(rounded(col(if (active) R.color.hero else R.color.card), 20))
    addView(LinearLayout(context).apply {
        gravity = Gravity.CENTER
        background = rounded(col(if (active) R.color.accent else R.color.hero), 14)
        addView(icon(res, col(if (active) R.color.on_accent else R.color.accent), 22))
    }, lp(dp(40), dp(40)))
    addView(label(title, 15f, bold = true).apply { setPadding(0, dp(12), 0, 0) })
    addView(label(sub, 12f, col(R.color.sub)).apply { setPadding(0, dp(2), 0, 0) })
    setOnClickListener { onClick() }
}
