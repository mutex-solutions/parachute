package dev.parachute.android.assist

import dev.parachute.android.AndroidHost
import dev.parachute.android.Core
import org.json.JSONObject

/**
 * What to ask aloud and what the user's words mean. The rules are the core's (`agent::ask` and the stop words of
 * parachute-voice), the same as on the desktop; this only calls them. When the core cannot answer, nothing is a yes.
 */
object Spoken {
    /** What Parachute offered at the end of a task that did not end well ("Want me to try again?"). */
    data class Offer(val kind: String, val question: String, val task: String, val asked: String = "", val until: Long = Long.MAX_VALUE) {
        companion object {
            const val TRY_AGAIN = "try_again"
            const val DID_IT_WORK = "did_it_work"
            /** It cannot be done, and nothing was asked; "try again" still works. */
            const val RETRY = "retry"
            const val TRY_QUESTION = "Want me to try again?"
        }
    }

    /**
     * [answer]: `yes`, `no` or `unclear` to the question. [stop], [goodbye]: nothing but that was said. [stopsWork]:
     * the looser test during a task. [next]: the words read against an [Offer]; [task] is what to run for `told`.
     * [onlyAnswer]: a bare yes or no, which is no request when nothing was asked.
     */
    data class Meaning(
        val answer: String, val stop: Boolean, val goodbye: Boolean, val stopsWork: Boolean, val next: String, val task: String,
        val onlyAnswer: Boolean,
    )

    private fun core(request: JSONObject): JSONObject =
        runCatching { JSONObject(Core.nativeRun(AndroidHost.shared, request.toString())) }.getOrDefault(JSONObject())

    /** The question for a risky step; [again] is the same with "I didn't catch that" before it; [tap] answers a yes to a payment. */
    data class Lines(val say: String, val again: String, val tap: String)

    fun question(step: StepAsk.Step): Lines {
        val reply = core(
            JSONObject().put("op", "question").put("what", step.what).put("subject", step.subject).put("app", step.app).put("to", step.to)
                .put("payment", step.payment),
        )
        val say = reply.optString("say").ifBlank { "Look at the pill first. Should I?" }
        return Lines(say, reply.optString("again").ifBlank { "Sorry, I didn't catch that. $say" }, reply.optString("tap").ifBlank { "This needs a tap on the pill." })
    }

    fun heard(text: String, question: String = "", offer: Offer? = null): Meaning {
        val request = JSONObject().put("op", "heard").put("text", text).put("question", question)
        offer?.let { request.put("offer", it.kind).put("task", it.task).put("asked", it.asked) }
        val r = core(request)
        return Meaning(
            r.optString("answer").ifBlank { "unclear" }, r.optBoolean("stop"), r.optBoolean("goodbye"), r.optBoolean("stops_work"),
            r.optString("next").ifBlank { "request" }, r.optString("task"), r.optBoolean("only_answer"),
        )
    }
}
