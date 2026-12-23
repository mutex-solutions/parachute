package dev.parachute.android.assist

import android.content.Context
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.SettingsStore
import dev.parachute.android.Speaker
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * Plan-check mode, the app's half: shows the plan on the pill ([UiState.Plan]), says it, and waits for the answer,
 * tapped ([dev.parachute.android.ui.UiAction.PlanAnswer]) or spoken (the session listens while a plan is [pending]).
 *
 * The core's half is `agent::plan` in parachute-core: with the setting "Check the plan with me first", or when the
 * request says "plan first", `ondevice.rs` calls the host method `plan {"summary","question","round"}` before it
 * acts. [host] is that method (wired in TaskRunner's host). It answers `{"answer":"approve"}`,
 * `{"answer":"reject"}` or `{"said":"the user's words"}`; the core reads the words ("yes", "no", or a change,
 * which makes a new plan).
 */
object PlanCheck {
    private const val WAIT_S = 30L

    /**
     * What is said after the plan. It holds no answer: with the core's "Shall I go ahead?" the user's "go ahead"
     * could not be told from Parachute's own voice in the microphone, and was dropped as an echo.
     */
    private const val QUESTION = "Is that what you want?"
    internal const val NOT_CLEAR = "Sorry, I didn't catch that. You can also tap Start."
    private val lock = Any()
    private var latch: CountDownLatch? = null
    private var reply: JSONObject? = null

    /** The plan whose unclear answer was already spoken about. */
    private var told: CountDownLatch? = null

    /** True while a plan is on the pill, waiting for its answer. */
    val pending: Boolean get() = synchronized(lock) { latch != null }

    /** The plan that waits, as a token to tell it from another one; null when none does. */
    internal val current: Any? get() = synchronized(lock) { latch }

    /** Shows [summary] and blocks the calling (worker) thread until the answer; no answer in half a minute is no. */
    fun askBlocking(summary: String, say: (() -> Unit)? = null): JSONObject {
        val mine = CountDownLatch(1)
        synchronized(lock) {
            latch?.countDown()
            latch = mine
            reply = null
        }
        val before = UiBus.current
        UiBus.publish(UiState.Plan(summary, android.os.SystemClock.uptimeMillis() + WAIT_S * 1000))
        say?.invoke()
        // A spoken answer counts too: the session opens the microphone while the plan waits.
        AssistantService.live?.listenForAnswer()
        mine.await(WAIT_S, TimeUnit.SECONDS)
        var answer = synchronized(lock) {
            val answer = reply?.takeIf { latch === mine } ?: JSONObject().put("answer", "reject")
            if (latch === mine) latch = null
            answer
        }
        // The microphone was open for this answer only.
        AssistantService.live?.answered()
        // "Stop" may have begun before a tap said yes: the work waits for those words (a stop is told to the runner).
        // Words that could not be read may have been one.
        if (answer.optString("answer") == "approve" && AssistantService.live?.hearOut() == false) answer = JSONObject().put("answer", "reject")
        // The card goes the moment it is answered, before anything is done: after a yes the pill is back to
        // "Thinking…" with its Stop; a spoken answer shows as heard while the core reads it.
        if (UiBus.current is UiState.Plan) {
            when {
                answer.optString("answer") == "reject" -> Unit // The run ends now and publishes its own result.
                before is UiState.Working -> UiBus.publish(before.copy(step = ""))
                else -> UiBus.publish(UiState.Working(summary, "", 0, android.os.SystemClock.uptimeMillis()))
            }
        }
        return answer
    }

    private fun finish(answer: JSONObject) = synchronized(lock) {
        if (latch != null) { reply = answer; latch?.countDown() }
    }

    /** A tapped answer (or Stop, or closing Parachute: no). Does nothing when no plan is waiting. */
    fun answer(yes: Boolean) = finish(JSONObject().put("answer", if (yes) "approve" else "reject"))

    /** A spoken answer, in the user's words: the core decides whether it is a yes, a no or a change to the plan. */
    fun said(text: String) = finish(JSONObject().put("said", text))

    /** An answer the recognizer did not stand by: says so once a plan, for the microphone may not be the reason next time. */
    fun unclear(session: AssistantService) {
        synchronized(lock) {
            if (latch == null || latch === told) return
            told = latch
        }
        val settings = SettingsStore(session).load()
        if (settings.speak) Speaker.say(session, NOT_CLEAR, settings)
    }

    /** The host method: `plan {"summary","say","question","round"}`; `say` is the plan without anything private ([QUESTION] is said instead of the core's) -> `{"ok":true,"result":{"answer":..} | {"said":..}}`. */
    fun host(argsJson: String): String {
        val args = JSONObject(argsJson)
        val summary = args.optString("summary")
        // Said aloud too when replies are spoken (the session's echo check keeps Parachute from answering itself).
        val context: Context? = AssistantService.live ?: PhoneUseAccessibilityService.instance
        val settings = context?.let { SettingsStore(it).load() }
        val result = askBlocking(summary) {
            if (context != null && settings != null && settings.speak) Speaker.say(context, "${args.optString("say").ifBlank { summary }} $QUESTION", settings)
        }
        Speaker.stop()
        return JSONObject().put("ok", true).put("result", result).toString()
    }
}
