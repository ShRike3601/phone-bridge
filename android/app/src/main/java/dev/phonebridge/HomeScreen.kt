package dev.phonebridge

import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** Landing screen: who we are connected to and how, "Open files", and the quick actions. Rebuilt on every state change (cheap). */
fun MainActivity.homeView(animate: Boolean = false): View {
    val c = vbox(padH = 18, padV = 6)
    val header = LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(4), dp(8), 0, dp(10))
        addView(vbox().apply {
            addView(eyebrow("Direct Device Bridge"))
            addView(displayLabel("Phone Bridge Link", 33f, bold = true).apply { setPadding(0, dp(2), 0, 0) })
        }, lp(0, WRAP, 1f))
        addView(iconButton(R.drawable.ic_settings, "Settings") { go("settings") })
    }
    c.addView(header)

    val heroCard = hero()
    c.addView(heroCard, lp(MATCH, WRAP).apply { topMargin = dp(6) })

    val revealed = mutableListOf<View>(header, heroCard)
    if (paired()) {
        val openFilesBtn = LinearLayout(this).apply {
            gravity = Gravity.CENTER
            minimumHeight = dp(60)
            background = pressable(rounded(col(R.color.accent), 18))
            addView(icon(R.drawable.ic_folder, col(R.color.on_accent), 20))
            addView(label("Open PC files", 16f, col(R.color.on_accent), bold = true).apply { setPadding(dp(12), 0, 0, 0) })
            alpha = if (on()) 1f else 0.45f
            isEnabled = on()
            setOnClickListener { openFiles() }
        }
        c.addView(openFilesBtn, lp(MATCH, WRAP).apply { topMargin = dp(16) })
        revealed.add(openFilesBtn)

        val quickHdr = eyebrow("Quick actions", col(R.color.sub)).apply { setPadding(dp(4), dp(28), 0, dp(10)) }
        c.addView(quickHdr)
        revealed.add(quickHdr)

        val sharing = ScreenService.active
        val tiles = listOf(
            tile(if (sharing) R.drawable.ic_stop else R.drawable.ic_cast, if (sharing) "Stop sharing" else "Share screen",
                if (sharing) "Streaming live" else "Mirror phone to PC", sharing) { toggleShare() },
            tile(R.drawable.ic_send, "Send clipboard", "Copy to PC") { sendClip() },
            tile(R.drawable.ic_paste, "Get clipboard", "Pull from PC") { getClip() },
        )
        tiles.chunked(2).forEach { pair ->
            val rowBox = LinearLayout(this).apply {
                pair.forEachIndexed { i, t -> addView(t, lp(0, MATCH, 1f).apply { if (i == 1) marginStart = dp(12) }) }
                if (pair.size == 1) addView(View(context), lp(0, MATCH, 1f).apply { marginStart = dp(12) })
            }
            c.addView(rowBox, lp(MATCH, WRAP).apply { bottomMargin = dp(12) })
            revealed.add(rowBox)
        }
    }
    c.addView(View(this), lp(MATCH, dp(16)))
    if (animate) revealed.forEachIndexed { i, v -> v.revealStagger(i) }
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
        pairing -> {
            heading = "Pairing…"; big = "Connecting to PC"
            sub = "Confirming the one-time code over TLS 1.3."
        }
        !paired() && lastError != null -> {
            heading = "Pairing failed"; big = "Try pairing again"
            sub = "$lastError\nMake sure your phone is on the same Wi-Fi (or plugged in via USB) and scan a fresh QR."
            button = "Scan pairing QR" to { scanQr() }
        }
        !paired() -> {
            heading = "Not paired yet"; big = "Pair your PC"
            sub = "Open Phone Bridge Link on your PC, go to Phones → Pair a phone, then scan the QR code."
            button = "Scan pairing QR" to { scanQr() }
        }
        !on() -> {
            heading = "Bridge is off"; big = name ?: "Your PC"
            sub = "All network activity is paused while off."
            button = "Turn bridge on" to { setOn(true) }
        }
        h != null -> { heading = "Connected to"; big = name ?: "your PC" }
        lastError == "WIFI_OFF" -> {
            heading = "Wi-Fi is turned off"; big = name ?: "Your PC"
            sub = "Turn Wi-Fi on so your phone can reach ${WifiDirect.ssid(prefs) ?: "your PC’s Wi-Fi Direct network"}."
            button = "Turn Wi-Fi on" to { openWifiPanel() }
        }
        lastError != null -> {
            heading = "Can't reach"; big = name ?: "your PC"
            sub = lastError
            button = "Try again" to { connect() }
        }
        else -> {
            heading = "Looking for your PC…"; big = name ?: "Your PC"
            sub = if (Links.mode(prefs) == "auto") "Trying USB cable, Wi-Fi and Tailscale." else Links.label(Links.mode(prefs))
        }
    }
    val card = vbox().apply {
        background = heroBackdrop(24)
        setPadding(dp(22), dp(22), dp(22), dp(22))
    }
    card.addView(LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        addView(LinearLayout(context).apply {
            gravity = Gravity.CENTER
            background = rounded(0x14FFFFFF, 16, strokeColor = col(R.color.hero_line))
            addView(icon(R.drawable.ic_laptop, col(R.color.accent), 30))
            alpha = if (h != null || !paired()) 1f else 0.55f
        }, lp(dp(56), dp(56)))
        addView(vbox().apply {
            setPadding(dp(16), 0, 0, 0)
            addView(eyebrow(heading, col(R.color.hero_sub)))
            addView(displayLabel(big, 28f, col(R.color.hero_ink), bold = true).apply { setPadding(0, dp(3), 0, 0) })
        }, lp(0, WRAP, 1f))
    })
    if (h != null && paired() && on()) {
        val linkIcon = when { h == Links.USB -> R.drawable.ic_usb; Links.isInternet(h) -> R.drawable.ic_globe; else -> R.drawable.ic_wifi }
        card.addView(LinearLayout(this).apply {
            addView(chip(linkIcon, Links.name(h), col(R.color.hero_ink), 0x16FFFFFF, border = col(R.color.hero_line)))
            addView(chip(R.drawable.ic_lock, "TLS 1.3", 0xFF77EEAA.toInt(), 0x265BE093, border = 0x445BE093), lp(WRAP, WRAP).apply { marginStart = dp(8) })
        }, lp(WRAP, WRAP).apply { topMargin = dp(16) })
    }
    if (sub != null) card.addView(label(sub, 13.5f, col(R.color.hero_sub), light = true).apply { setPadding(0, dp(10), 0, 0) })
    val offBtn: (() -> Unit)? = if (paired() && on() && !pairing) { { setOn(false) } } else null
    if (button != null || offBtn != null) {
        card.addView(LinearLayout(this).apply {
            button?.let { (text, act) ->
                addView(TextView(context).apply {
                    this.text = text
                    textSize = 14.5f
                    typeface = bodyFont(bold = true)
                    gravity = Gravity.CENTER
                    setTextColor(col(R.color.on_accent))
                    background = pressable(rounded(col(R.color.accent), 99))
                    setPadding(dp(22), 0, dp(22), 0)
                    setOnClickListener { act() }
                }, lp(WRAP, dp(46)))
            }
            offBtn?.let { act ->
                addView(TextView(context).apply {
                    text = "Turn bridge off"
                    textSize = 14f
                    typeface = bodyFont(bold = true)
                    gravity = Gravity.CENTER
                    setTextColor(col(R.color.hero_ink))
                    background = pressable(rounded(0x16FFFFFF, 99, strokeColor = col(R.color.hero_line)))
                    setPadding(dp(20), 0, dp(20), 0)
                    setOnClickListener { act() }
                }, lp(WRAP, dp(46)).apply { if (button != null) marginStart = dp(10) })
            }
        }, lp(WRAP, WRAP).apply { topMargin = dp(18) })
    }
    return card
}

private fun MainActivity.tile(res: Int, title: String, sub: String, active: Boolean = false, onClick: () -> Unit) = vbox(16, 16).apply {
    minimumHeight = dp(122)
    background = pressable(rounded(
        color = col(if (active) R.color.accent_soft else R.color.card),
        radius = 18,
        strokeColor = col(if (active) R.color.accent else R.color.line),
    ))
    addView(LinearLayout(context).apply {
        gravity = Gravity.CENTER
        background = rounded(col(if (active) R.color.accent else R.color.accent_soft), 12)
        addView(icon(res, col(if (active) R.color.on_accent else R.color.accent), 20))
    }, lp(dp(38), dp(38)))
    addView(label(title, 15f, bold = true).apply { setPadding(0, dp(14), 0, 0) })
    addView(label(sub, 12.5f, col(R.color.sub), light = true).apply { setPadding(0, dp(2), 0, 0) })
    setOnClickListener { onClick() }
}
