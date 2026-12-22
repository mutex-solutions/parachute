package dev.parachute.android.assist

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService

/**
 * The Quick Settings tile: one press opens the assistant over whatever is on screen, the next closes it.
 * Lit while the assistant is open.
 */
class ParachuteTile : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        val tile = qsTile ?: return
        tile.state = if (AssistantService.isOpen) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.label = "Parachute"
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) tile.subtitle = if (AssistantService.isOpen) "Open" else "Tap to talk"
        tile.updateTile()
    }

    override fun onClick() {
        super.onClick()
        val intent = Entry.intent(this, "tile")
        // Closing the shade and starting from an activity lets the service start with the microphone.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startActivityAndCollapse(PendingIntent.getActivity(this, 20, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        } else {
            @Suppress("DEPRECATION", "StartActivityAndCollapseDeprecated")
            startActivityAndCollapse(intent)
        }
    }

    companion object {
        /** Asks the system to call [onStartListening] again, so the tile shows the new state. */
        fun refresh(context: Context) {
            runCatching { requestListeningState(context, ComponentName(context, ParachuteTile::class.java)) }
        }
    }
}
