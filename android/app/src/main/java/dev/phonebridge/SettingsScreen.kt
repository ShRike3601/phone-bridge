package dev.phonebridge

import android.app.AlertDialog
import android.view.View
import android.widget.ScrollView
import android.widget.Switch

/** Settings: bridge on/off, link mode, app lock, forget, about. */
fun MainActivity.settingsView(): View {
    val c = vbox(padH = 18, padV = 6)
    val version = packageManager.getPackageInfo(packageName, 0).versionName
    // Negative margin lines the back arrow up with the file browser's (the column has 18 dp padding).
    c.addView(topBar(
        vbox().apply {
            addView(eyebrow("Preferences · v$version", col(R.color.sub)))
            addView(displayLabel("Settings", 30f, bold = true))
        },
        { go("home") }
    ), lp(MATCH, WRAP).apply { marginStart = -dp(14) })
    fun section(name: String, vararg rows: View) {
        c.addView(eyebrow(name, col(R.color.sub)).apply { setPadding(dp(4), dp(22), 0, dp(8)) })
        c.addView(card().apply { rows.forEachIndexed { i, r ->
            if (i > 0) addView(View(context).apply { setBackgroundColor(col(R.color.line)) }, lp(MATCH, 1).apply { marginStart = dp(20) })
            addView(r)
        } })
    }
    fun switch(v: Boolean) = Switch(this).apply { isChecked = v; isClickable = false; isFocusable = false }

    if (paired()) {
        section("Connection",
            row("Bridge", if (on()) "On: stays linked to your PC" else "Off: no network activity at all", end = switch(on())) { setOn(!on()) },
            row("Link", Links.label(Links.mode(prefs)) + (WifiDirect.ssid(prefs)?.let { " · Wi-Fi Direct: $it" } ?: ""), end = icon(R.drawable.ic_chevron, col(R.color.sub))) { chooseLink() },
            row("Tailscale only when away",
                if (!Tailscale.installed(this)) "Install Tailscale to reach your PC from anywhere"
                else "Turned on when your PC is out of reach at home, off when you're back",
                end = switch(Tailscale.auto(this))) { prefs.edit().putBoolean("ts_auto", !Tailscale.auto(this)).apply(); if (!Tailscale.auto(this)) Tailscale.home(this); go("settings") },
        )
        fun pillBadge(text: String, fg: Int, bg: Int) = monoLabel(text, 10f, fg, bold = true).apply {
            setPadding(dp(9), dp(4), dp(9), dp(4))
            background = rounded(bg, 99, strokeColor = fg, strokeWidthDp = 1)
            setOnClickListener(null)
            isClickable = false
            isFocusable = false
        }
        val shared = PhoneShare.listTrees(this)
        val shareRows = mutableListOf<View>()
        val allGranted = PhoneShare.hasAllFilesPermission()
        val allPref = PhoneShare.allMode(this)
        val allEff = PhoneShare.effectiveAllMode(this)
        val allSub = when {
            allEff == "editor" -> "Editor · PC can view, upload, rename & delete"
            allEff == "viewer" -> "Viewer · PC can view & download only"
            allPref != "off" && !allGranted -> "Tap to grant Android's all files permission"
            else -> "Off · share only folders you pick below"
        }
        val allBadge = pillBadge(
            when (allEff) { "editor" -> "EDITOR"; "viewer" -> "VIEWER"; else -> "OFF" },
            when (allEff) { "editor" -> col(R.color.good); "viewer" -> col(R.color.slot_files); else -> col(R.color.sub) },
            when (allEff) { "editor" -> col(R.color.good_bg); "viewer" -> col(R.color.slot_files_bg); else -> col(R.color.bg_stone) }
        )
        shareRows.add(row("All files access", allSub, end = allBadge) {
            val opts = arrayOf(
                "Off (only shared folders)",
                "Viewer (read-only)",
                "Editor (read, upload, rename & delete)"
            )
            val checked = when (allPref) { "viewer" -> 1; "editor" -> 2; else -> 0 }
            AlertDialog.Builder(this)
                .setTitle("All files access")
                .setSingleChoiceItems(opts, checked) { dlg, which ->
                    dlg.dismiss()
                    val m = when (which) { 1 -> "viewer"; 2 -> "editor"; else -> "off" }
                    PhoneShare.setAllMode(this, m)
                    if (m != "off" && !PhoneShare.hasAllFilesPermission()) {
                        toast("Turn on 'Allow access to manage all files' for Phone Bridge Link")
                        openAllFilesPermission()
                    }
                    go("settings")
                }
                .setNegativeButton("Cancel", null)
                .show()
        })
        shared.forEach { tree ->
            val badge = pillBadge(
                if (tree.mode == "editor") "EDITOR" else "VIEWER",
                if (tree.mode == "editor") col(R.color.good) else col(R.color.slot_files),
                if (tree.mode == "editor") col(R.color.good_bg) else col(R.color.slot_files_bg)
            )
            val desc = if (tree.mode == "editor") "Editor · read, upload, rename & delete" else "Viewer · read-only access"
            shareRows.add(row(tree.name, desc, col(R.color.text), end = badge) {
                val opts = arrayOf(
                    "Viewer (read-only)",
                    "Editor (read, upload, rename & delete)",
                    "Stop sharing"
                )
                AlertDialog.Builder(this)
                    .setTitle(tree.name)
                    .setItems(opts) { _, which ->
                        when (which) {
                            0 -> { PhoneShare.setTreeMode(this, tree.uri, "viewer"); go("settings") }
                            1 -> {
                                if (PhoneShare.setTreeMode(this, tree.uri, "editor")) {
                                    toast("${tree.name} set to Editor")
                                    go("settings")
                                } else {
                                    toast("Pick \"${tree.name}\" again to grant Editor (write) access")
                                    pickShareFolder("editor")
                                }
                            }
                            2 -> { PhoneShare.removeTree(this, tree.uri); go("settings") }
                        }
                    }
                    .setNegativeButton("Cancel", null)
                    .show()
            })
        }
        shareRows.add(row("Add folder to share with PC", "Pick a folder like DCIM or Downloads", col(R.color.slot_files)) {
            AlertDialog.Builder(this)
                .setTitle("Share folder access")
                .setItems(arrayOf("Viewer (read-only)", "Editor (read, upload, rename & delete)")) { _, which ->
                    pickShareFolder(if (which == 1) "editor" else "viewer")
                }
                .setNegativeButton("Cancel", null)
                .show()
        })
        section("Folders shared with PC", *shareRows.toTypedArray())

        section("Privacy",
            row("Fingerprint lock", "Unlock needed after a minute away", end = switch(prefs.getBoolean("lock", false))) { toggleLock() },
        )
        section("This phone",
            row("Phone name", DeviceStatus.localLabel(this), end = icon(R.drawable.ic_chevron, col(R.color.sub))) {
                val act = this
                val input = android.widget.EditText(act).apply {
                    hint = DeviceStatus.friendlyName(act)
                    setText(prefs.getString("phone_nick", "") ?: "")
                    setSingleLine()
                }
                AlertDialog.Builder(act)
                    .setTitle("Phone display name")
                    .setMessage("Shown on your PC’s home screen when connected. Leave blank to use ${DeviceStatus.friendlyName(act)}.")
                    .setView(input)
                    .setPositiveButton("Save") { _, _ ->
                        val v = input.text.toString().trim().take(40)
                        if (v.isEmpty()) prefs.edit().remove("phone_nick").apply()
                        else prefs.edit().putString("phone_nick", v).apply()
                        connect()
                        go("settings")
                    }
                    .setNegativeButton("Cancel", null)
                    .show()
            },
        )
        section("PC",
            row(prefs.getString("laptop", null) ?: "Your PC", "Paired · its key is pinned on this phone") {},
            row("Forget this PC", "You will need to pair again", col(R.color.danger)) { forget() },
        )
    }
    section("About",
        row("Phone Bridge Link $version", "Private and offline: end-to-end encrypted, no cloud, no tracking.") {},
    )
    c.addView(View(this), lp(MATCH, dp(20)))
    return ScrollView(this).apply { addView(c) }
}

fun MainActivity.forget() = AlertDialog.Builder(this).setMessage("Forget this PC? You will need to pair again.")
    .setPositiveButton("Forget") { _, _ -> prefs.edit().clear().apply(); host = null; stack.clear(); names.clear(); lastError = null; go("home"); refresh() }
    .setNegativeButton("Cancel", null).show()
