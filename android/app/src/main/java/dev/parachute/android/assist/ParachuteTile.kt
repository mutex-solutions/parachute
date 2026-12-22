package dev.parachute.android.assist

import android.app.PendingIntent
import android.content.ComponentName
import android.content.Context
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import dev.parachute.android.R
import dev.parachute.android.SettingsStore
import dev.parachute.android.TaskRunner
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState

/**
 * The Quick Settings tile (spec §6.1): "Tap to talk" opens the assistant over whatever is on screen, the
 * next press closes it; while Parachute works the tile is lit and says "Tap to stop".
 */
class ParachuteTile : TileService() {
    /** Remembered, so the setup screen can show the tile step as done however the tile was added. */
    private fun remember(added: Boolean) =
        getSharedPreferences("app", MODE_PRIVATE).edit().putBoolean("tile_added", added).apply()

    override fun onTileAdded() { super.onTileAdded(); remember(true) }
    override fun onTileRemoved() { super.onTileRemoved(); remember(false) }

    override fun onStartListening() {
        super.onStartListening()
        shown = this
        remember(true)
        update()
    }

    override fun onStopListening() {
        if (shown === this) shown = null
        super.onStopListening()
    }

    /** Draws the tile for the state of the session and the task. */
    private fun update() {
        val tile = qsTile ?: return
        val working = TaskRunner.running
        val asks = UiBus.current is UiState.Approval || UiBus.current is UiState.Plan
        tile.state = if (AssistantService.isOpen || working || asks) Tile.STATE_ACTIVE else Tile.STATE_INACTIVE
        tile.label = "Parachute"
        tile.icon = Icon.createWithResource(this, R.drawable.ic_parachute_small)
        // About 14 letters fit under the name before Android cuts the line.
        tile.subtitle = when {
            asks -> "Answer needed"
            working -> "Tap to stop"
            // The microphone is on, or the pill only waits: the tile says which.
            AssistantService.isOpen -> if (UiBus.current is UiState.Listening || AssistantService.hears) "Listening" else "Open"
            !SettingsStore(this).load().ready -> "Not set up yet"
            else -> "Tap to talk"
        }
        tile.contentDescription = "Parachute"
        tile.stateDescription = tile.subtitle
        tile.updateTile()
    }

    override fun onClick() {
        super.onClick()
        // While Parachute works, the tile is a Stop button.
        if (TaskRunner.running) {
            dev.parachute.android.assist.PlanCheck.answer(false) // A waiting plan is refused by Stop too.
            TaskRunner.stop()
            return
        }
        // The tile toggles: a second press closes the assistant, whatever the setup is missing by now.
        if (AssistantService.isOpen) {
            AssistantService.close()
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
            // While the shade is open the tile is already listening: draw it again directly.
            val tile = shown
            if (tile != null) Handler(Looper.getMainLooper()).post { runCatching { tile.update() } }
            else runCatching { requestListeningState(context, ComponentName(context, ParachuteTile::class.java)) }
        }

        /** The tile instance the shade shows right now, if any. */
        @Volatile private var shown: ParachuteTile? = null
    }
}
