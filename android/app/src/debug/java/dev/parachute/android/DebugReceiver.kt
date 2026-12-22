package dev.parachute.android

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import java.io.File

/**
 * Debug builds only (this file and its manifest entry are in src/debug): lets a computer drive the app over adb
 * for tests. The receiver demands the DUMP permission, which adb's shell has and other apps do not.
 *
 *   adb shell am broadcast -n dev.parachute.android/.DebugReceiver -a dev.parachute.android.debug.SET \
 *       --es api anthropic --es base_url http://10.0.0.5:8317 --es key "$KEY" --es model some-model
 *   ... -a dev.parachute.android.debug.RUN --es task "Turn on Dark theme"
 *   ... -a dev.parachute.android.debug.LISTEN --es wav speech.wav     (a file in the app's files/ folder)
 *   ... -a dev.parachute.android.debug.STOP
 *   ... -a dev.parachute.android.debug.UI --es state working --es text "Turn on Dark theme"   (see UiDebug)
 *
 * RUN and LISTEN go through the activity, so they take exactly the path a tap on Run or the mic takes.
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
                )
                store.save(next)
                Log.i(TAG, "settings saved: $next")
            }
            "$PREFIX.RUN" -> {
                TaskRunner.testStream = if (intent.hasExtra("stream")) intent.getBooleanExtra("stream", true) else null
                withActivity(context) { it.runForTest(intent.getStringExtra("task").orEmpty()) }
            }
            "$PREFIX.LISTEN" -> {
                val wav = intent.getStringExtra("wav")?.let { File(context.filesDir, File(it).name) }
                if (wav != null && !wav.canRead()) Log.w(TAG, "no such file in files/: ${wav.name}")
                else withActivity(context) { it.listenForTest(wav) }
            }
            "$PREFIX.STOP" -> TaskRunner.stop()
            "$PREFIX.UI" -> UiDebug.handle(context, intent)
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
