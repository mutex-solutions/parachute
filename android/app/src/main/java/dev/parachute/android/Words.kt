package dev.parachute.android

import org.json.JSONObject

/**
 * What Parachute shows and says when a task ends.
 *
 * The words are written in one place, the shared core (`crates/parachute-core/src/agent/say.rs`): the reply of a run
 * carries `user_text` (to show) and `spoken_text` (to say). They are an answer ("Today is Tuesday.") or "Done.", or
 * a plain sentence for a run that went wrong. The app never builds a result from the outcome's `summary`, the
 * planner's note or a progress line: those are the log's words and the planner's orders to itself.
 */
data class Words(val shown: String, val spoken: String) {
    companion object {
        private const val STOPPED = "Stopped."

        /** The words for [reply] (`{"ok","user_text","spoken_text","outcome"}` or `{"ok":false,"error"}`). */
        fun of(reply: JSONObject, stopped: Boolean): Words {
            if (stopped) return Words(STOPPED, STOPPED)
            val shown = reply.optString("user_text").trim()
            if (shown.isNotEmpty()) return Words(shown, reply.optString("spoken_text").trim().ifEmpty { shown })
            // The run never started (no screen to read, the core failed): the error is already a sentence for the user.
            val error = reply.optString("error").trim().trimEnd('.')
            return if (error.isEmpty()) Words("I could not start.", "I could not start.")
            else Words(sentence(error), "I could not start. ${sentence(error)}")
        }

        private fun sentence(text: String) = text.replaceFirstChar { it.uppercase() } + "."
    }
}
