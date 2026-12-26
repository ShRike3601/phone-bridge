package dev.phonebridge

import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** Landing screen in Studio Slate: connected PC hero, Open PC files CTA, and color-coded quick actions. */
fun MainActivity.homeView(animate: Boolean = false): View {
    val c = vbox(padH = 18, padV = 6)
    val header = LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(4), dp(8), 0, dp(10))
        addView(vbox().apply {
            addView(eyebrow("Direct Bridge"))
            addView(displayLabel("Phone Bridge Link", 30f, bold = true).apply { setPadding(0, dp(2), 0, 0) })
        }, lp(0, WRAP, 1f))
        addView(LinearLayout(context).apply {
            gravity = Gravity.CENTER
            background = rounded(col(R.color.card), 99, strokeColor = col(R.color.line))
            addView(iconButton(R.drawable.ic_settings, "Settings") { go("settings") })
        }, lp(dp(44), dp(44)))
    }
    c.addView(header)

    val heroCard = hero()
    c.addView(heroCard, lp(MATCH, WRAP).apply { topMargin = dp(4) })

    val revealed = mutableListOf<View>(header, heroCard)
    if (paired()) {
        val openFilesBtn = LinearLayout(this).apply {
            gravity = Gravity.CENTER
            minimumHeight = dp(56)
            background = pressable(rounded(col(R.color.accent), 16))
            addView(icon(R.drawable.ic_folder, col(R.color.on_accent), 20))
            addView(label("Open PC files", 15.5f, col(R.color.on_accent), bold = true).apply { setPadding(dp(10), 0, 0, 0) })
            alpha = if (on()) 1f else 0.45f
            isEnabled = on()
            setOnClickListener { openFiles() }
        }
        c.addView(openFilesBtn, lp(MATCH, WRAP).apply { topMargin = dp(14) })
        revealed.add(openFilesBtn)

        val quickHdr = eyebrow("Quick actions", col(R.color.sub)).apply { setPadding(dp(4), dp(22), 0, dp(10)) }
        c.addView(quickHdr)
        revealed.add(quickHdr)

        val sharing = ScreenService.active
        val pcName = prefs.getString("laptop", null) ?: "your PC"
        val topRow = LinearLayout(this).apply {
            addView(slotTile(
                if (sharing) R.drawable.ic_stop else R.drawable.ic_cast,
                if (sharing) "Stop sharing" else "Share screen",
                if (sharing) "Streaming live" else "Live mirror",
                R.color.slot_screen, R.color.slot_screen_bg, sharing
            ) { toggleShare() }, lp(0, MATCH, 1f))
            addView(slotTile(
                R.drawable.ic_send, "Send clip", "Copy to PC",
                R.color.slot_clip, R.color.slot_clip_bg, false
            ) { sendClip() }, lp(0, MATCH, 1f).apply { marginStart = dp(12) })
        }
        c.addView(topRow, lp(MATCH, WRAP).apply { bottomMargin = dp(12) })
        revealed.add(topRow)

        val clipRow = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(14))
            background = pressable(rounded(col(R.color.card), 16, strokeColor = col(R.color.line)))
            addView(LinearLayout(context).apply {
                gravity = Gravity.CENTER
                background = rounded(col(R.color.slot_files_bg), 12)
                addView(icon(R.drawable.ic_paste, col(R.color.slot_files), 20))
            }, lp(dp(40), dp(40)))
            addView(vbox().apply {
                setPadding(dp(12), 0, 0, 0)
                addView(label("Get PC clipboard", 14.5f, bold = true))
                addView(label("Pull text from $pcName", 12.5f, col(R.color.sub)))
            }, lp(0, WRAP, 1f))
            setOnClickListener { getClip() }
        }
        c.addView(clipRow, lp(MATCH, WRAP))
        revealed.add(clipRow)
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
        background = heroBackdrop(22)
        setPadding(dp(20), dp(20), dp(20), dp(20))
    }
    card.addView(LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        addView(LinearLayout(context).apply {
            gravity = Gravity.CENTER
            background = rounded(
                col(if (h != null && on()) R.color.good_bg else R.color.slot_files_bg),
                14,
            )
            addView(icon(R.drawable.ic_laptop, col(if (h != null && on()) R.color.good else R.color.slot_files), 26))
            alpha = if (h != null || !paired()) 1f else 0.55f
        }, lp(dp(50), dp(50)))
        addView(vbox().apply {
            setPadding(dp(14), 0, 0, 0)
            addView(eyebrow(heading, col(R.color.hero_sub)))
            addView(displayLabel(big, 24f, col(R.color.hero_ink), bold = true).apply { setPadding(0, dp(2), 0, 0) })
        }, lp(0, WRAP, 1f))
    })
    if (h != null && paired() && on()) {
        val linkIcon = when { h == Links.USB -> R.drawable.ic_usb; Links.isInternet(h) -> R.drawable.ic_globe; else -> R.drawable.ic_wifi }
        card.addView(LinearLayout(this).apply {
            addView(chip(linkIcon, Links.name(h), col(R.color.slot_clip), col(R.color.slot_clip_bg)))
            addView(chip(R.drawable.ic_lock, "TLS 1.3", col(R.color.good), col(R.color.good_bg)), lp(WRAP, WRAP).apply { marginStart = dp(8) })
        }, lp(WRAP, WRAP).apply { topMargin = dp(14) })
    }
    if (sub != null) card.addView(label(sub, 13f, col(R.color.hero_sub)).apply { setPadding(0, dp(10), 0, 0) })
    val offBtn: (() -> Unit)? = if (paired() && on() && !pairing) { { setOn(false) } } else null
    if (button != null || offBtn != null) {
        val (pct, chg, _) = DeviceStatus.batteryInfo(this)
        card.addView(LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            button?.let { (text, act) ->
                addView(TextView(context).apply {
                    this.text = text
                    textSize = 13.5f
                    typeface = bodyFont(bold = true)
                    gravity = Gravity.CENTER
                    setTextColor(col(R.color.on_accent))
                    background = pressable(rounded(col(R.color.accent), 99))
                    setPadding(dp(20), 0, dp(20), 0)
                    setOnClickListener { act() }
                }, lp(WRAP, dp(42)))
            }
            offBtn?.let { act ->
                addView(TextView(context).apply {
                    text = "Turn bridge off"
                    textSize = 13f
                    typeface = bodyFont(bold = true)
                    gravity = Gravity.CENTER
                    setTextColor(col(R.color.hero_ink))
                    background = pressable(rounded(col(R.color.bg_stone), 99, strokeColor = col(R.color.hero_line)))
                    setPadding(dp(16), 0, dp(16), 0)
                    setOnClickListener { act() }
                }, lp(WRAP, dp(40)).apply { if (button != null) marginStart = dp(8) })
            }
            addView(View(context), lp(0, 1, 1f))
            if (pct != null && paired()) {
                addView(monoLabel("$pct%${if (chg) " ⚡" else ""}", 11.5f, col(if (chg) R.color.good else R.color.hero_sub), bold = true))
            }
        }, lp(MATCH, WRAP).apply { topMargin = dp(14) })
    }
    return card
}

private fun MainActivity.slotTile(res: Int, title: String, sub: String, fgColor: Int, bgColor: Int, active: Boolean, onClick: () -> Unit) = vbox(14, 14).apply {
    minimumHeight = dp(108)
    background = pressable(rounded(
        color = col(if (active) bgColor else R.color.card),
        radius = 16,
        strokeColor = col(if (active) fgColor else R.color.line),
    ))
    addView(LinearLayout(context).apply {
        gravity = Gravity.CENTER
        background = rounded(col(if (active) fgColor else bgColor), 10)
        addView(icon(res, col(if (active) R.color.on_accent else fgColor), 18))
    }, lp(dp(34), dp(34)))
    addView(label(title, 14f, bold = true).apply { setPadding(0, dp(12), 0, 0) })
    addView(label(sub, 12f, col(R.color.sub)).apply { setPadding(0, dp(1), 0, 0) })
    setOnClickListener { onClick() }
}
