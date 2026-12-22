package dev.parachute.android.app

import android.app.Activity
import android.os.SystemClock
import android.widget.Toast
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.AndroidHost
import dev.parachute.android.Core
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject
import kotlin.concurrent.thread
import kotlin.math.abs
import kotlin.math.sin

/**
 * The pill demo: a fixed story with the real pill and the real engine, and no AI, no key and no microphone.
 * It "hears" a sentence, opens Settings with a fixed program through the core, goes Home and shows the result.
 * Used by the welcome screen ("Try the demo") and the self-test ("Play the pill demo"). Stop on the pill ends it.
 */
object PillDemo {
    const val SENTENCE = "Open Settings, then come back home"

    /** A fixed program: open the Settings app and wait until its window is there. */
    const val OPEN_SETTINGS = """{"version":1,"steps":[{"open":"com.android.settings"},
        {"wait_until":{"test":{"window":"com.android.settings"},"timeout_ms":8000,"stable_ms":300}}],
        "goal":{"window":"com.android.settings"}}"""

    /** A fixed program: press Home and wait until Settings is gone. */
    const val GO_HOME = """{"version":1,"steps":[{"key":{"window":"com.android.settings","chord":"Home"}},
        {"wait_until":{"test":{"not":{"window":"com.android.settings"}},"timeout_ms":8000,"stable_ms":300}}],
        "goal":{"not":{"window":"com.android.settings"}}}"""

    @Volatile var running = false
        private set
    @Volatile private var stopped = false

    private val stopper = UiBus.ActionListener { if (it is UiAction.Stop || it is UiAction.Dismiss) stopped = true }

    /** Runs one fixed program through the core's "do" operation and returns its reply. */
    fun doProgram(program: String): JSONObject =
        JSONObject(Core.nativeRun(AndroidHost.shared, JSONObject().put("op", "do").put("program", JSONObject(program)).toString()))

    /**
     * Plays the story. Needs the accessibility service (it draws the pill); says so when it is off.
     * The activity steps back first, because the pill hides while Parachute's own screens are in front.
     */
    fun play(activity: Activity) {
        if (running) return
        if (PhoneUseAccessibilityService.instance == null) {
            Toast.makeText(activity, "Turn on Accessibility first: it draws the pill.", Toast.LENGTH_LONG).show()
            return
        }
        running = true
        stopped = false
        if (AssistantService.isOpen) AssistantService.close(activity)
        activity.moveTaskToBack(true)
        UiBus.addActionListener(stopper)
        thread(name = "pill-demo") {
            try { story() } finally {
                UiBus.removeActionListener(stopper)
                running = false
            }
        }
    }

    private fun story() {
        pause(700)
        val words = SENTENCE.split(' ')
        val start = SystemClock.uptimeMillis()
        val span = 2600L
        while (!stopped) {
            val t = SystemClock.uptimeMillis() - start
            if (t > span) break
            val shown = words.take((t * (words.size + 1) / span).toInt().coerceAtMost(words.size)).joinToString(" ")
            UiBus.publish(UiState.Listening(0.25f + 0.6f * abs(sin(t / 130.0)).toFloat(), shown))
            pause(66)
        }
        if (end()) return
        UiBus.publish(UiState.Heard(SENTENCE))
        pause(900)
        if (end()) return
        val began = SystemClock.uptimeMillis()
        UiBus.publish(UiState.Working(SENTENCE, "Opening Settings", 0, began))
        val opened = doProgram(OPEN_SETTINGS).optBoolean("ok")
        pause(1400)
        if (end()) return
        UiBus.publish(UiState.Working(SENTENCE, "Going Home", 1, began))
        val home = doProgram(GO_HOME).optBoolean("ok")
        pause(900)
        if (end()) return
        val done = UiState.Done(opened && home, if (opened && home) "That was the demo: a fixed script, no AI." else "The demo could not control the screen. Run the self-test.")
        UiBus.publish(done)
        pause(6000)
        if (UiBus.current === done) UiBus.publish(UiState.Hidden)
    }

    /** True when Stop was pressed: hides the pill. */
    private fun end(): Boolean {
        if (stopped) UiBus.publish(UiState.Hidden)
        return stopped
    }

    private fun pause(ms: Long) {
        val until = SystemClock.uptimeMillis() + ms
        while (!stopped && SystemClock.uptimeMillis() < until) Thread.sleep(30)
    }
}
