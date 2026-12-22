package dev.parachute.android.assist

import dev.parachute.android.AndroidHost
import dev.parachute.android.Core
import org.json.JSONObject

/**
 * Smart end of turn. The phone's recognizer ends a turn on silence alone, which cuts a sentence at a pause
 * ("open the clock and … set a timer"). The core has the word rules that tell an unfinished sentence from a
 * finished one, the same ones as on the desktop (parachute-voice, `semantic::completeness`); this asks them.
 */
object Turn {
    /**
     * How long to wait for the rest of [text], in milliseconds: the preset's longest silence when the sentence is
     * clearly unfinished, 0 when it is finished or cannot be told (then it runs at once, as before).
     */
    fun waitFor(text: String, preset: String): Int {
        val request = JSONObject().put("op", "turn").put("text", text).put("preset", preset)
        val reply = runCatching { JSONObject(Core.nativeRun(AndroidHost.shared, request.toString())) }.getOrNull() ?: return 0
        return if (reply.optString("sense") == "incomplete") reply.optInt("max_silence_ms", 1600) else 0
    }
}
