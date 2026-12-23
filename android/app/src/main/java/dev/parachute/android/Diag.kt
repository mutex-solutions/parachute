package dev.parachute.android

import android.util.Log

/**
 * What a run may write to Logcat, which other tools on the phone and bug reports can read. An `event` is a fixed
 * word, a code, a count or a time. A `text` may hold what the user asked for, said, or has on the screen: only debug
 * builds log it. Everything in src/main that has such a text logs through here (DiagTest checks it).
 */
internal object Diag {
    fun log(tag: String, event: String?, text: String? = null) {
        message(BuildConfig.DEBUG, event, text)?.let { Log.i(tag, it) }
    }

    /** The line to log, or null for none. */
    fun message(debug: Boolean, event: String?, text: String?): String? = if (debug) text ?: event else event
}
