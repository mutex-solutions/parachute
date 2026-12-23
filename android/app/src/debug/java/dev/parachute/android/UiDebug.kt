package dev.parachute.android

import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import dev.parachute.android.ui.Overlay
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import kotlin.math.abs
import kotlin.math.sin

/**
 * Debug builds only: publishes any [UiState] on the [UiBus] from adb, so every look of the pill, the edge glow and
 * the tap marks can be shown and recorded without a model, a microphone or a task. Also logs each [dev.parachute.android.ui.UiAction]
 * the pill sends (tag ParachuteUi), so taps on the pill can be checked.
 *
 *   B="adb shell am broadcast -n dev.parachute.android/.DebugReceiver -a dev.parachute.android.debug.UI"
 *   $B --es state idle | hidden
 *   $B --es state listening [--es text "turn on dark"] [--ef level 0.6]
 *   $B --es state voice --es text "Turn on dark theme"      (4 s of listening with a moving level and growing words)
 *   $B --es state heard --es text "Turn on dark theme"
 *   $B --es state plan --es text "Open Settings, then Display, and switch Dark theme on."
 *   $B --es state working --es text "Turn on dark theme" [--es step "Opening Settings"] [--ei steps 2]
 *   $B --es state approval --es text 'click "Delete"' [--ei seconds 20] [--es subject "1m Timer" --es detail "00:51" --es app Clock --ei l .. --ei t .. --ei r .. --ei b ..]
 *   $B --es state acting --ei l 100 --ei t 900 --ei r 500 --ei b 1040
 *   $B --es state done --es text "Dark theme is on." [--ez ok false]
 *   $B --es state error --es text "The model did not answer."
 *   $B --es state run --es text "Turn on Dark theme"       (a real task, started without the activity)
 *   $B --es state tour                                      (every state in turn, about 30 s)
 *   $B --es wallpaper ember|lagoon|dusk                     (a test wallpaper, for another Material You palette)
 *   $B --ez reduce true|false                               (Parachute's own "Reduce motion" setting)
 *   $B --ez fallback true                                   (draw the Android 11/12 effects; reopen the pill)
 */
object UiDebug {
    private const val TAG = "ParachuteUi"
    private val main = Handler(Looper.getMainLooper())
    private var logging = false
    private var nextId = 1000L

    fun handle(context: Context, intent: Intent) {
        if (!logging) {
            logging = true
            UiBus.addActionListener { Log.i(TAG, "action: $it") }
            TaskRunner.wireUi()
        }
        if (intent.hasExtra("fallback")) Overlay.forceFallback = intent.getBooleanExtra("fallback", false)
        // The app's own "Reduce motion" switch, as the settings screen stores it.
        if (intent.hasExtra("reduce")) context.applicationContext.getSharedPreferences("settings", Context.MODE_PRIVATE)
            .edit().putBoolean("reduce_motion", intent.getBooleanExtra("reduce", false)).apply()
        intent.getStringExtra("wallpaper")?.let { wallpaper(context, it) }
        val text = intent.getStringExtra("text").orEmpty()
        main.removeCallbacksAndMessages(null)
        when (intent.getStringExtra("state")) {
            "hidden" -> UiBus.publish(UiState.Hidden)
            "idle" -> UiBus.publish(UiState.Idle)
            "listening" -> UiBus.publish(UiState.Listening(intent.getFloatExtra("level", 0.3f), text))
            "voice" -> voice(text.ifEmpty { "Turn on dark theme" }, 4000) {}
            "heard" -> UiBus.publish(UiState.Heard(text))
            "plan" -> UiBus.publish(UiState.Plan(text, SystemClock.uptimeMillis() + 30_000))
            "working" -> UiBus.publish(
                UiState.Working(text, intent.getStringExtra("step") ?: "", intent.getIntExtra("steps", 0), SystemClock.uptimeMillis()),
            )
            "approval" -> UiBus.publish(
                UiState.Approval(
                    nextId++, text, SystemClock.uptimeMillis() + intent.getIntExtra("seconds", 20) * 1000L,
                    intent.getStringExtra("subject").orEmpty(), intent.getStringExtra("detail").orEmpty(), intent.getStringExtra("app").orEmpty(),
                    if (intent.hasExtra("l")) listOf(intent.getIntExtra("l", 0), intent.getIntExtra("t", 0), intent.getIntExtra("r", 0), intent.getIntExtra("b", 0)) else null,
                    intent.getStringExtra("message").orEmpty(), intent.getStringExtra("to").orEmpty(),
                ),
            )
            "acting" -> UiBus.publish(
                UiState.ActingAt(intent.getIntExtra("l", 300), intent.getIntExtra("t", 1000), intent.getIntExtra("r", 780), intent.getIntExtra("b", 1140)),
            )
            "done" -> UiBus.publish(UiState.Done(intent.getBooleanExtra("ok", true), text, intent.getStringExtra("request").orEmpty()))
            "error" -> UiBus.publish(UiState.Error(text))
            "tour" -> tour()
            // The agent tapping under the pill, for a few seconds: the pill steps back, Stop stays.
            "under" -> kotlin.concurrent.thread { kotlinx.coroutines.runBlocking { Overlay.passThrough(listOf(intent.getIntExtra("l", 300) to intent.getIntExtra("t", 200))) { kotlinx.coroutines.delay(intent.getIntExtra("seconds", 4) * 1000L) } } }
            "run" -> TaskRunner.start(context, text)
        }
    }

    /** Listening for [ms] with a level that moves like speech and words that arrive one by one. */
    private fun voice(sentence: String, ms: Long, then: () -> Unit) {
        val start = SystemClock.uptimeMillis()
        val words = sentence.split(' ')
        val tick = object : Runnable {
            override fun run() {
                val t = SystemClock.uptimeMillis() - start
                if (t >= ms) { then(); return }
                val s = t / 1000f
                val speaking = t > 500 && t < ms - 500
                val level = if (speaking) (0.25f + 0.75f * abs(sin(s * 7.3f) * sin(s * 2.1f + 0.6f))).coerceIn(0f, 1f) else 0.03f
                val heard = words.take(((t - 500f) / (ms - 1200f) * words.size + 1).toInt().coerceIn(0, words.size)).joinToString(" ")
                UiBus.publish(UiState.Listening(level, if (t > 500) heard else ""))
                main.postDelayed(this, 33)
            }
        }
        tick.run()
    }

    /** Sets a plain test wallpaper ("ember": warm, "lagoon": green-blue), so Material You gives another palette. */
    private fun wallpaper(context: Context, name: String) {
        val colors = when (name) {
            "ember" -> intArrayOf(0xFFFFB36B.toInt(), 0xFFF0623D.toInt(), 0xFF5A1630.toInt())
            "lagoon" -> intArrayOf(0xFF9BE8C8.toInt(), 0xFF179C8E.toInt(), 0xFF0B2E45.toInt())
            else -> intArrayOf(0xFFB9A8FF.toInt(), 0xFF5B46E0.toInt(), 0xFF141028.toInt())
        }
        val b = android.graphics.Bitmap.createBitmap(1080, 2400, android.graphics.Bitmap.Config.ARGB_8888)
        val p = android.graphics.Paint()
        p.shader = android.graphics.LinearGradient(0f, 0f, 700f, 2400f, colors, null, android.graphics.Shader.TileMode.CLAMP)
        android.graphics.Canvas(b).drawPaint(p)
        runCatching { android.app.WallpaperManager.getInstance(context).setBitmap(b) }.onFailure { Log.w(TAG, "wallpaper: $it") }
    }

    private fun tour() {
        val task = "Turn on dark theme"
        var at = 0L
        fun step(after: Long, block: () -> Unit) { at += after; main.postDelayed(block, at) }
        UiBus.publish(UiState.Idle)
        step(2500) { voice(task, 4000) { UiBus.publish(UiState.Heard(task)) } }
        step(6500) { UiBus.publish(UiState.Plan("Open Settings, go to Display, and switch Dark theme on.", SystemClock.uptimeMillis() + 30_000)) }
        val t0 = SystemClock.uptimeMillis() + at + 3500
        step(3500) { UiBus.publish(UiState.Working(task, "", 0, t0)) }
        step(1800) { UiBus.publish(UiState.Working(task, "Open Settings to find the display options.", 0, t0)) }
        step(1500) { UiBus.publish(UiState.ActingAt(120, 1180, 960, 1330)) }
        step(700) { UiBus.publish(UiState.Working(task, "Open Display and switch Dark theme on.", 1, t0)) }
        step(1600) { UiBus.publish(UiState.ActingAt(820, 1560, 1010, 1680)) }
        step(900) { UiBus.publish(UiState.Approval(nextId++, "Change the system setting “Dark theme”", SystemClock.uptimeMillis() + 6000)) }
        step(4500) { UiBus.publish(UiState.Working(task, "Checking the result…", 2, t0)) }
        step(2200) { UiBus.publish(UiState.Done(true, "Dark theme is on.")) }
        step(4500) { UiBus.publish(UiState.Error("The model did not answer. Check the connection and try again.")) }
        step(3500) { UiBus.publish(UiState.Idle) }
        step(2500) { UiBus.publish(UiState.Hidden) }
    }
}
