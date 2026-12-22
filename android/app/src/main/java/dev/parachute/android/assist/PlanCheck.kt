package dev.parachute.android.assist

import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * Plan-check mode, the app's half: shows the plan on the pill ([UiState.Plan]) and waits for yes or no, tapped
 * ([dev.parachute.android.ui.UiAction.PlanAnswer]) or spoken (the session listens while a plan is [pending]).
 *
 * The core's half is the `PlanApprover` trait (parachute-core, built in the voice-turns work). On Android its
 * implementation calls the host method `plan {"summary": "..."}` and expects `{"approved": bool}`:
 * [host] is that method, wired in TaskRunner's host.
 * TODO(plan-check): once PlanApprover is merged, make crates/parachute-android/src/ondevice.rs pass an approver
 * that calls host "plan" when settings.plan_check is true (the setting is already sent, see AppSettings.forCore).
 */
object PlanCheck {
    private const val WAIT_S = 60L
    private val lock = Any()
    private var latch: CountDownLatch? = null
    private var go = false

    /** True while a plan is on the pill, waiting for its answer. */
    val pending: Boolean get() = synchronized(lock) { latch != null }

    /** Shows [summary] and blocks the calling (worker) thread until the answer; no answer in a minute is no. */
    fun askBlocking(summary: String): Boolean {
        val mine = CountDownLatch(1)
        synchronized(lock) {
            latch?.countDown()
            latch = mine
            go = false
        }
        UiBus.publish(UiState.Plan(summary))
        // A spoken yes or no counts too: the session opens the microphone while the plan waits.
        AssistantService.live?.listenForAnswer()
        mine.await(WAIT_S, TimeUnit.SECONDS)
        return synchronized(lock) {
            val answer = go && latch === mine
            if (latch === mine) latch = null
            answer
        }
    }

    /** The answer, from a tap or from speech. Does nothing when no plan is waiting. */
    fun answer(yes: Boolean) = synchronized(lock) {
        go = yes
        latch?.countDown()
    }

    /** The host method: `plan {"summary": "..."}` -> `{"ok":true,"result":{"approved":bool}}`. */
    fun host(argsJson: String): String {
        val yes = askBlocking(JSONObject(argsJson).optString("summary"))
        return JSONObject().put("ok", true).put("result", JSONObject().put("approved", yes)).toString()
    }

    private val YES = setOf("yes", "yeah", "yep", "sure", "ok", "okay", "go", "do", "proceed", "continue", "correct", "right")
    private val NO = setOf("no", "nope", "stop", "cancel", "don't", "dont", "wait", "wrong", "never")

    /** What a spoken answer means: true = go, false = don't, null = neither was said. "No" wins over "yes". */
    fun spoken(text: String): Boolean? {
        val words = text.lowercase().split(Regex("[^\\p{L}']+")).filter { it.isNotBlank() }
        return when {
            words.any { it in NO } -> false
            words.any { it in YES } -> true
            else -> null
        }
    }
}
