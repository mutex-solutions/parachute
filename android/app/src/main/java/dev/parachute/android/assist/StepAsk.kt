package dev.parachute.android.assist

import dev.parachute.android.Diag
import dev.parachute.android.SettingsStore
import dev.parachute.android.Speaker

/**
 * A risky step's question, aloud. The pill shows the step whole, with its two buttons; this says a short question
 * ("Delete it?") and takes the spoken answer from the open session. The rules:
 *
 *  - The microphone opens only after the question has been spoken, so Parachute's own voice, or a word said before
 *    the question, is never the answer. No piece of a question is a yes either (the core sees to that).
 *  - Only a clear yes allows the step. An unclear answer is asked once more; a second one ends it as "No answer".
 *  - The question ends with the pill's: a tap, Stop, closing and the countdown need nothing from here.
 */
object StepAsk {
    private const val TAG = "ParachuteAssistant"

    /** One question. [answer] gets true, false, or null when there was no clear answer. */
    class Question internal constructor(val say: String, val again: String, val answer: (Boolean?) -> Unit) {
        internal var repeated = false
    }

    /** The question that waits for its answer, or null. */
    @Volatile var current: Question? = null
        private set

    /** Asks about [what] (the core's words; [subject] is the thing on the screen) when a session is open to hear it. */
    fun begin(what: String, subject: String, answer: (Boolean?) -> Unit) {
        val session = AssistantService.live ?: return
        val (say, again) = Spoken.question(what, subject)
        current = Question(say, again, answer)
        speak(session, say)
        session.listenForAnswer()
    }

    /** The step was answered, by whatever way, or its time is up. */
    fun end() {
        val q = current ?: return
        current = null
        if (Speaker.speaking == q.say || Speaker.speaking == q.again) Speaker.stop()
        AssistantService.live?.answered()
    }

    /** The user said [text] after the question [q]. Main thread. */
    fun said(q: Question, text: String) {
        if (q !== current) return
        val answer = Spoken.heard(text, q.say).answer
        Diag.log(TAG, "step answer by voice: $answer")
        when {
            answer == "yes" -> q.answer(true)
            answer == "no" -> q.answer(false)
            q.repeated -> q.answer(null)
            else -> {
                q.repeated = true
                AssistantService.live?.let { speak(it, q.again); it.listenForAnswer() }
            }
        }
    }

    private fun speak(session: AssistantService, line: String) {
        val settings = SettingsStore(session).load()
        if (settings.speak) Speaker.say(session, line, settings)
    }
}
