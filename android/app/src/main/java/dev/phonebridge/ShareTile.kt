package dev.phonebridge

import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

/** Quick Settings tile: tap to start screen share (via the app, for Android's consent prompt) or stop it. */
class ShareTile : TileService() {
    override fun onStartListening() {
        qsTile?.apply {
            state = if (ScreenService.active) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
            label = if (ScreenService.active) "Stop sharing" else "Share to laptop"
            updateTile()
        }
    }

    override fun onClick() {
        if (ScreenService.active) {
            startService(Intent(this, ScreenService::class.java).setAction("stop"))
            qsTile?.apply { state = Tile.STATE_INACTIVE; label = "Share to laptop"; updateTile() }
            return
        }
        val i = Intent(this, MainActivity::class.java).setAction(MainActivity.ACTION_SHARE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        if (Build.VERSION.SDK_INT >= 34) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 0, i, PendingIntent.FLAG_IMMUTABLE))
        } else @Suppress("DEPRECATION") startActivityAndCollapse(i)
    }
}
