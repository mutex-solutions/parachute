package dev.parachute.android.assist

import dev.parachute.android.Diag
import dev.parachute.android.SettingsStore
import dev.parachute.android.Speaker
import dev.parachute.android.ui.UiBus

/**
 * A risky step's question, aloud. The pill shows the step whole, with its two buttons; this says a short question
 * ("Delete it?") and takes the spoken answer from the open session. The rules:
 *
 *  - The microphone opens only after the question has been spoken, so Parachute's own voice, or a word said before
 *    the question, is never the answer. No piece of a question is a yes either (the core sees to that).
 *  - Only a clear yes allows the step. An unclear answer is asked once more; a second one ends it as "No answer".
 *  - Words the recognizer was not sure of, barely heard, or never confirmed ([VoiceTiming.doubt]) are no yes.
 *  - A payment is allowed by a tap only, also when everything else is hands-free.
 *  - A text longer than the card cannot be allowed before its end was on show, by voice as by the button.
 *  - The question ends with the pill's: a tap, Stop, closing and the countdown need nothing from here.
 */
object StepAsk {
    private const val TAG = "ParachuteAssistant"
    private const val MORE_TO_READ = "There's more to read. Scroll to the end first."

    /**
     * What is asked about: the core's words for the step, the thing on the screen it acts on, the app, who gets the
     * message, and whether it moves money.
     */
    data class Step(val what: String, val subject: String = "", val app: String = "", val to: String = "", val payment: Boolean = false)

    /** One question. [answer] gets true, false, or null when there was no clear answer. */
    class Question internal constructor(val id: Long, val say: String, val again: String, val tap: String, val payment: Boolean, val answer: (Boolean?) -> Unit) {
        internal var repeated = false
    }

    /** The question that waits for its answer, or null. */
    @Volatile var current: Question? = null
        private set

    /** Asks about [step] in the pill's question [id] when a session is open to hear it. */
    fun begin(id: Long, step: Step, answer: (Boolean?) -> Unit) {
        val session = AssistantService.live ?: return
        val lines = Spoken.question(step)
        current = Question(id, lines.say, lines.again, lines.tap, step.payment, answer)
        speak(session, lines.say)
        session.listenForAnswer()
    }

    /** The step was answered, by whatever way, or its time is up. */
    fun end() {
        val q = current ?: return
        current = null
        if (Speaker.speaking in listOf(q.say, q.again, q.tap, MORE_TO_READ)) Speaker.stop()
        AssistantService.live?.answered()
    }

    /** The user said [text] after the question [q]; [doubt] is [dev.parachute.android.VoiceTiming.doubt]. Main thread. */
    fun said(q: Question, text: String, doubt: String) {
        if (q !== current) return
        val heard = Spoken.heard(text, q.say).answer
        // A yes needs the recognizer's final, clearly heard words. A no does not.
        val answer = if (heard == "yes" && doubt.isNotEmpty()) "unclear" else heard
        val event = "step answer by voice: $answer" + if (answer != heard) " ($heard, but $doubt)" else ""
        Diag.log(TAG, event, "$event: \"$text\"")
        when {
            answer == "yes" && q.payment -> ask(q.tap)
            // The rule of the yes button: not before the end of a long text was on show. The time keeps running.
            answer == "yes" && UiBus.readable != q.id -> ask(MORE_TO_READ)
            answer == "yes" -> q.answer(true)
            answer == "no" -> q.answer(false)
            q.repeated -> q.answer(null)
            else -> {
                q.repeated = true
                ask(q.again)
            }
        }
    }

    private fun ask(line: String) { AssistantService.live?.let { speak(it, line); it.listenForAnswer() } }

    private fun speak(session: AssistantService, line: String) {
        val settings = SettingsStore(session).load()
        if (settings.speak) Speaker.say(session, line, settings)
    }
}
