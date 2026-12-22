package dev.parachute.android.assist

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.graphics.drawable.Icon
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import dev.parachute.android.R
import dev.parachute.android.TaskRunner

/**
 * The Quick Settings tile (spec §6.1): "Talk" opens the assistant over whatever is on screen, the next press
 * closes it; while Parachute works the tile is lit and says "Stop".
 */
class ParachuteTile : TileService() {
    /** Remembered, so the setup screen can show the tile step as done however the tile was added. */
    private fun remember(added: Boolean) =
        getSharedPreferences("app", MODE_PRIVATE).edit().putBoolean("tile_added", added).apply()

    override fun onTileAdded() { super.onTileAdded(); remember(true) }
    override fun onTileRemoved() { super.onTileRemoved(); remember(false) }

    override fun onStartListening() {
        super.onStartListening()
        val tile = qsTile ?: return
        remember(true)
        val working = TaskRunner.running
        tile.state = if (AssistantService.isOpen || working) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.label = "Parachute"
        tile.icon = Icon.createWithResource(this, R.drawable.ic_parachute_small)
        tile.subtitle = when {
            working -> "Working · tap to stop"
            AssistantService.isOpen -> "Listening"
            else -> "Talk"
        }
        tile.contentDescription = "Parachute, ${tile.subtitle}"
        tile.updateTile()
    }

    override fun onClick() {
        super.onClick()
        // While Parachute works, the tile is a Stop button.
        if (TaskRunner.running) {
            TaskRunner.stop()
            return
        }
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
