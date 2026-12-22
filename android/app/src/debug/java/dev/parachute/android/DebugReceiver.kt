package dev.parachute.android

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import java.io.File

/**
 * Debug builds only (this file and its manifest entry are in src/debug): lets a computer drive the app over adb
 * for tests. The receiver demands the DUMP permission, which adb's shell has and other apps do not.
 *
 *   adb shell am broadcast -n dev.parachute.android/.DebugReceiver -a dev.parachute.android.debug.SET \
 *       --es api anthropic --es base_url http://10.0.0.5:8317 --es key "$KEY" --es model some-model
 *   ... -a dev.parachute.android.debug.RUN --es task "Turn on Dark theme"
 *   ... -a dev.parachute.android.debug.LISTEN --es wav speech.wav     (a file in the app's files/ folder)
 *   ... -a dev.parachute.android.debug.ACT --es action Dismiss     (what the pill's buttons do)
 *   ... -a dev.parachute.android.debug.PLAN --es summary "..."     (show a plan, log the answer)
 *   ... -a dev.parachute.android.debug.STOP
 *
 * RUN goes through the activity and LISTEN through the assistant session, so they take exactly the path a typed
 * or a spoken task takes.
 */
class DebugReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action) {
            "$PREFIX.SET" -> {
                val store = SettingsStore(context)
                val s = store.load()
                fun text(name: String, old: String) = intent.getStringExtra(name) ?: old
                val next = s.copy(
                    api = text("api", s.api), baseUrl = text("base_url", s.baseUrl), key = text("key", s.key),
                    model = text("model", s.model), checkModel = text("check_model", s.checkModel),
                    jevKey = text("jev_key", s.jevKey), elevenKey = text("eleven_key", s.elevenKey),
                    speak = intent.getBooleanExtra("speak", s.speak),
                    turn = text("turn", s.turn), theme = text("theme", s.theme),
                    keepListening = intent.getBooleanExtra("keep_listening", s.keepListening),
                    planCheck = intent.getBooleanExtra("plan_check", s.planCheck),
                )
                if (intent.hasExtra("welcomed")) store.welcomed = intent.getBooleanExtra("welcomed", true)
                store.save(next)
                Log.i(TAG, "settings saved: $next")
            }
            "$PREFIX.RUN" -> {
                TaskRunner.testStream = if (intent.hasExtra("stream")) intent.getBooleanExtra("stream", true) else null
                withActivity(context) { it.runForTest(intent.getStringExtra("task").orEmpty()) }
            }
            // The WAV replaces the microphone for the next listen. If the assistant is open it listens now;
            // otherwise open it next: adb shell am start -n dev.parachute.android/.assist.TalkActivity
            "$PREFIX.LISTEN" -> {
                val wav = intent.getStringExtra("wav")?.let { File(context.filesDir, File(it).name) }
                if (wav != null && !wav.canRead()) Log.w(TAG, "no such file in files/: ${wav.name}")
                else {
                    AssistantService.testAudio = wav
                    if (AssistantService.isOpen) UiBus.act(UiAction.TapToTalk)
                }
            }
            // What the pill's buttons do: TapToTalk, Stop, Dismiss, OpenSettings, PlanYes, PlanNo.
            "$PREFIX.ACT" -> when (intent.getStringExtra("action")) {
                "TapToTalk" -> UiBus.act(UiAction.TapToTalk)
                "Stop" -> UiBus.act(UiAction.Stop)
                "Dismiss" -> UiBus.act(UiAction.Dismiss)
                "OpenSettings" -> UiBus.act(UiAction.OpenSettings)
                "PlanYes" -> UiBus.act(UiAction.PlanAnswer(true))
                "PlanNo" -> UiBus.act(UiAction.PlanAnswer(false))
            }
            // Shows a plan as plan-check mode would, and logs the answer (the core's side is not wired yet).
            "$PREFIX.PLAN" -> kotlin.concurrent.thread {
                val yes = dev.parachute.android.assist.PlanCheck.askBlocking(intent.getStringExtra("summary") ?: "Open Settings and turn on Dark theme.")
                Log.i(TAG, "plan answered: $yes")
            }
            "$PREFIX.STOP" -> TaskRunner.stop()
        }
    }

    /** The activity must be on screen first: `adb shell am start -n dev.parachute.android/.MainActivity`. */
    private fun withActivity(context: Context, block: (MainActivity) -> Unit) {
        val activity = MainActivity.current
        if (activity == null) Log.w(TAG, "open the app first") else activity.runOnUiThread { block(activity) }
    }

    private companion object {
        const val TAG = "ParachuteDebug"
        const val PREFIX = "dev.parachute.android.debug"
    }
}
