package dev.phonebridge

import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView

/** Landing screen: flat matte carbon/paper with solid Mint, Sky, Yellow, and Pink accents (no gradients). */
fun MainActivity.homeView(animate: Boolean = false): View {
    val c = vbox(padH = 18, padV = 6)
    val myVer = runCatching { packageManager.getPackageInfo(packageName, 0).versionName }.getOrNull().orEmpty()
    val header = LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(dp(4), dp(8), 0, dp(10))
        addView(vbox().apply {
            addView(eyebrow("Direct Bridge" + if (myVer.isNotEmpty()) "  ·  v$myVer" else "", col(R.color.good)))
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

    val myCode = runCatching {
        val pi = packageManager.getPackageInfo(packageName, 0)
        if (android.os.Build.VERSION.SDK_INT >= 28) pi.longVersionCode.toInt() else @Suppress("DEPRECATION") pi.versionCode
    }.getOrDefault(0)
    val latestCode = prefs.getInt("latest_code", 0)
    val latestVer = prefs.getString("latest_ver", null)
    val updateUrl = prefs.getString("update_url", null)
    if (latestCode > myCode && !updateUrl.isNullOrEmpty()) {
        val banner = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(14), dp(12), dp(14), dp(12))
            background = pressable(rounded(col(R.color.slot_clip_bg), 15, strokeColor = col(R.color.warn)))
            addView(vbox().apply {
                addView(label("Update available${if (!latestVer.isNullOrEmpty()) " (v$latestVer)" else ""}", 13.5f, col(R.color.warn), bold = true))
                addView(label("Tap to download so new PC features work cleanly.", 11.5f, col(R.color.text)))
            }, lp(0, WRAP, 1f))
            addView(icon(R.drawable.ic_download, col(R.color.warn), 18))
            setOnClickListener { runCatching { startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(updateUrl))) } }
        }
        c.addView(banner, lp(MATCH, WRAP).apply { topMargin = dp(10) })
    }

    val revealed = mutableListOf<View>(header, heroCard)
    if (paired()) {
        val openFilesBtn = LinearLayout(this).apply {
            gravity = Gravity.CENTER
            minimumHeight = dp(54)
            background = pressable(rounded(col(R.color.accent), 99))
            addView(icon(R.drawable.ic_folder, col(R.color.on_accent), 19))
            addView(label("Open PC files", 15f, col(R.color.on_accent), bold = true).apply { setPadding(dp(10), 0, 0, 0) })
            alpha = if (on()) 1f else 0.45f
            isEnabled = on()
            setOnClickListener { openFiles() }
        }
        c.addView(openFilesBtn, lp(MATCH, WRAP).apply { topMargin = dp(14) })
        revealed.add(openFilesBtn)

        val quickHdr = eyebrow("Tools", col(R.color.sub)).apply { setPadding(dp(4), dp(20), 0, dp(9)) }
        c.addView(quickHdr)
        revealed.add(quickHdr)

        val sharing = ScreenService.active
        val camOn = CamService.active
        val micOn = MicService.active

        val r1 = LinearLayout(this).apply {
            addView(slotTile(R.drawable.ic_send, "Send files", "Phone → PC", R.color.slot_mint, R.color.slot_mint_bg, false) { pickFilesToSend() }, lp(0, MATCH, 1f))
            addView(slotTile(if (sharing) R.drawable.ic_stop else R.drawable.ic_cast, if (sharing) "Stop screen" else "Share screen", if (sharing) "Live mirror" else "Mirror to PC", R.color.slot_screen, R.color.slot_screen_bg, sharing) { toggleShare() }, lp(0, MATCH, 1f).apply { marginStart = dp(10) })
        }
        c.addView(r1, lp(MATCH, WRAP).apply { bottomMargin = dp(10) })
        revealed.add(r1)

        val r2 = LinearLayout(this).apply {
            addView(slotTile(if (camOn) R.drawable.ic_stop else R.drawable.ic_video, if (camOn) "Stop camera" else "PC Webcam", if (camOn) "Streaming live" else "Camera to PC", R.color.slot_files, R.color.slot_files_bg, camOn) { toggleCam() }, lp(0, MATCH, 1f))
            addView(slotTile(if (micOn) R.drawable.ic_stop else R.drawable.ic_audio, if (micOn) "Stop mic" else "PC Mic", if (micOn) "Audio live" else "Mic to PC", R.color.slot_clip, R.color.slot_clip_bg, micOn) { toggleMic() }, lp(0, MATCH, 1f).apply { marginStart = dp(10) })
        }
        c.addView(r2, lp(MATCH, WRAP).apply { bottomMargin = dp(10) })
        revealed.add(r2)

        val r3 = LinearLayout(this).apply {
            addView(slotTile(R.drawable.ic_send, "Send clip", "Copy to PC", R.color.slot_files, R.color.slot_files_bg, false) { sendClip() }, lp(0, MATCH, 1f))
            addView(slotTile(R.drawable.ic_paste, "Get clip", "Pull from PC", R.color.slot_screen, R.color.slot_screen_bg, false) { getClip() }, lp(0, MATCH, 1f).apply { marginStart = dp(10) })
        }
        c.addView(r3, lp(MATCH, WRAP))
        revealed.add(r3)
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
        pairing -> { heading = "Pairing…"; big = "Connecting to PC"; sub = "Confirming one-time code over TLS 1.3." }
        !paired() && lastError != null -> {
            heading = "Pairing failed"; big = "Try pairing again"
            sub = "$lastError\nScan a fresh QR from your PC."
            button = "Scan pairing QR" to { scanQr() }
        }
        !paired() -> {
            heading = "Not paired yet"; big = "Pair your PC"
            sub = "Open Phone Bridge Link on your PC → Phones → Pair a phone, then scan the QR."
            button = "Scan pairing QR" to { scanQr() }
        }
        !on() -> {
            heading = "Bridge is off"; big = name ?: "Your PC"
            sub = "No network activity while off."
            button = "Turn bridge on" to { setOn(true) }
        }
        h != null -> { heading = "Connected to"; big = name ?: "your PC" }
        lastError == "WIFI_OFF" -> {
            heading = "Wi-Fi is turned off"; big = name ?: "Your PC"
            sub = "Turn Wi-Fi on to reach ${WifiDirect.ssid(prefs) ?: "your PC"}."
            button = "Turn Wi-Fi on" to { openWifiPanel() }
        }
        lastError != null -> {
            heading = "Can't reach"; big = name ?: "your PC"; sub = lastError
            button = "Try again" to { connect() }
        }
        else -> {
            heading = "Looking for PC…"; big = name ?: "Your PC"
            sub = if (Links.mode(prefs) == "auto") "Trying USB, Wi-Fi and Tailscale." else Links.label(Links.mode(prefs))
        }
    }
    val card = vbox().apply {
        background = heroBackdrop(20)
        setPadding(dp(18), dp(18), dp(18), dp(18))
    }
    card.addView(LinearLayout(this).apply {
        gravity = Gravity.CENTER_VERTICAL
        addView(LinearLayout(context).apply {
            gravity = Gravity.CENTER
            background = rounded(col(if (h != null && on()) R.color.good_bg else R.color.slot_files_bg), 13)
            addView(icon(R.drawable.ic_laptop, col(if (h != null && on()) R.color.good else R.color.slot_files), 25))
            alpha = if (h != null || !paired()) 1f else 0.55f
        }, lp(dp(48), dp(48)))
        addView(vbox().apply {
            setPadding(dp(13), 0, 0, 0)
            addView(eyebrow(heading, col(R.color.hero_sub)))
            addView(displayLabel(big, 23f, col(R.color.hero_ink), bold = true).apply { setPadding(0, dp(2), 0, 0) })
        }, lp(0, WRAP, 1f))
    })
    if (h != null && paired() && on()) {
        val linkIcon = when { h == Links.USB -> R.drawable.ic_usb; Links.isInternet(h) -> R.drawable.ic_globe; else -> R.drawable.ic_wifi }
        card.addView(LinearLayout(this).apply {
            addView(chip(linkIcon, Links.name(h), col(R.color.slot_files), col(R.color.slot_files_bg)))
            addView(chip(R.drawable.ic_lock, "TLS 1.3", col(R.color.good), col(R.color.good_bg)), lp(WRAP, WRAP).apply { marginStart = dp(8) })
        }, lp(WRAP, WRAP).apply { topMargin = dp(12) })
    }
    if (sub != null) card.addView(label(sub, 12.5f, col(R.color.hero_sub)).apply { setPadding(0, dp(9), 0, 0) })
    val offBtn: (() -> Unit)? = if (paired() && on() && !pairing) { { setOn(false) } } else null
    if (button != null || offBtn != null) {
        val (pct, chg, _) = DeviceStatus.batteryInfo(this)
        card.addView(LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            button?.let { (text, act) ->
                addView(TextView(context).apply {
                    this.text = text; textSize = 13f; typeface = bodyFont(bold = true); gravity = Gravity.CENTER
                    setTextColor(col(R.color.on_accent))
                    background = pressable(rounded(col(R.color.accent), 99))
                    setPadding(dp(18), 0, dp(18), 0)
                    setOnClickListener { act() }
                }, lp(WRAP, dp(40)))
            }
            offBtn?.let { act ->
                addView(TextView(context).apply {
                    text = "Turn bridge off"; textSize = 12.5f; typeface = bodyFont(bold = true); gravity = Gravity.CENTER
                    setTextColor(col(R.color.hero_ink))
                    background = pressable(rounded(col(R.color.bg_stone), 99, strokeColor = col(R.color.hero_line)))
                    setPadding(dp(15), 0, dp(15), 0)
                    setOnClickListener { act() }
                }, lp(WRAP, dp(38)).apply { if (button != null) marginStart = dp(8) })
            }
            addView(View(context), lp(0, 1, 1f))
            if (pct != null && paired()) {
                addView(monoLabel("$pct%${if (chg) " ⚡" else ""}", 11.5f, col(if (chg) R.color.good else R.color.hero_sub), bold = true))
            }
        }, lp(MATCH, WRAP).apply { topMargin = dp(13) })
    }
    return card
}

private fun MainActivity.slotTile(res: Int, title: String, sub: String, fgColor: Int, bgColor: Int, active: Boolean, onClick: () -> Unit) = vbox(13, 13).apply {
    minimumHeight = dp(98)
    background = pressable(rounded(
        color = col(if (active) bgColor else R.color.card),
        radius = 15,
        strokeColor = col(if (active) fgColor else R.color.line),
    ))
    addView(LinearLayout(context).apply {
        gravity = Gravity.CENTER
        background = rounded(col(if (active) fgColor else bgColor), 10)
        addView(icon(res, col(if (active) R.color.bg else fgColor), 18))
    }, lp(dp(34), dp(34)))
    addView(label(title, 13.5f, bold = true).apply { setPadding(0, dp(10), 0, 0) })
    addView(label(sub, 11.5f, col(R.color.sub)).apply { setPadding(0, dp(1), 0, 0) })
    setOnClickListener { onClick() }
}
