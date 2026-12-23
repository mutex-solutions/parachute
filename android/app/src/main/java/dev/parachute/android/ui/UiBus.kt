package dev.parachute.android.ui

import android.os.Handler
import android.os.Looper
import java.util.concurrent.CopyOnWriteArrayList

/**
 * The one contract between what drives Parachute (the assistant session, voice, [dev.parachute.android.TaskRunner])
 * and what draws it (the pill, the screen-edge glow, the tap marks). Producers call [publish]; the overlay listens.
 * The overlay sends the user's choices back with [act]. Listeners are called on the main thread.
 */
sealed class UiState {
    /**
     * The time a question has left, shared by the pill (which draws it) and by whoever asked. It stands still while
     * the user's finger reads the text, for [MAX_HOLD] ms in all, so a lost touch can never keep a question open.
     */
    class Countdown(private val deadline: Long) {
        private var heldSince = 0L
        private var held = 0L
        @Synchronized fun hold(on: Boolean, now: Long) {
            if (on && heldSince == 0L) heldSince = now
            if (!on && heldSince != 0L) { held += now - heldSince; heldSince = 0L }
        }
        /** Milliseconds left at [now]; zero or less: time is up. */
        @Synchronized fun left(now: Long): Long =
            deadline + minOf(held + (if (heldSince != 0L) now - heldSince else 0L), MAX_HOLD) - now
        private companion object { const val MAX_HOLD = 60_000L }
    }

    /** Nothing on screen. */
    object Hidden : UiState()
    /** The assistant is open and waiting (the pill stays on top until dismissed). */
    object Idle : UiState()
    /** Listening; [level] is the live microphone level 0..1, [partial] the words heard so far. */
    data class Listening(val level: Float, val partial: String) : UiState()
    /** The request as understood, before the agent starts. */
    data class Heard(val text: String) : UiState()
    /** Plan-check mode: the short plan, waiting for yes/no (spoken or tapped) until [deadlineAt] (uptime ms; 0: no limit). */
    data class Plan(val summary: String, val deadlineAt: Long = 0L) : UiState()
    /** The agent is in charge: [title] of the task, current [step], steps done, start time (uptime ms). Glow on. */
    data class Working(val title: String, val step: String, val stepsDone: Int, val startedAt: Long) : UiState()
    /**
     * A risky step waits for approval; no answer by [deadlineAt] (uptime ms) means no. When known: [subject] is the
     * thing the step acts on ("1m Timer"), [detail] more about it, [app] the app's name, and [target] the control on
     * screen (pixels: left, top, right, bottom) for the outline. For a message about to be sent, [message] is its
     * literal text and [to] the name of the open chat; both are empty when the screen does not say.
     */
    data class Approval(
        val id: Long, val action: String, val deadlineAt: Long,
        val subject: String = "", val detail: String = "", val app: String = "", val target: List<Int>? = null,
        val message: String = "", val to: String = "", val clock: Countdown = Countdown(deadlineAt),
        /** It spends or moves money: a spoken yes is not enough. */
        val payment: Boolean = false,
    ) : UiState()
    /** The agent is about to act at this screen rectangle (pixels), for the tap mark. Transient. */
    data class ActingAt(val left: Int, val top: Int, val right: Int, val bottom: Int) : UiState()
    /** The run ended: [ok], the [result] to show (also spoken), and the [request] it answers. */
    data class Done(val ok: Boolean, val result: String, val request: String = "") : UiState()
    /** Something went wrong, in plain words. */
    data class Error(val message: String) : UiState()
}

/** What the user did on the overlay. */
sealed class UiAction {
    object TapToTalk : UiAction()
    object Stop : UiAction()
    object Dismiss : UiAction()
    object OpenSettings : UiAction()
    /** A tap on a problem: to the place where it is fixed, or one more try. */
    object Fix : UiAction()
    data class Answer(val approvalId: Long, val allow: Boolean) : UiAction()
    data class PlanAnswer(val go: Boolean) : UiAction()
}

object UiBus {
    fun interface StateListener { fun onState(state: UiState) }
    fun interface ActionListener { fun onAction(action: UiAction) }

    private val main = Handler(Looper.getMainLooper())
    private val states = CopyOnWriteArrayList<StateListener>()
    private val actions = CopyOnWriteArrayList<ActionListener>()

    /** The last published state (ActingAt is transient and not kept). */
    @Volatile var current: UiState = UiState.Hidden
        private set

    /**
     * The id of the question whose text was on show to its end, set by the pill. A yes by voice needs it, like the
     * yes button does; before the pill has drawn the card there is none.
     */
    @Volatile var readable = 0L

    fun publish(state: UiState) = synchronized(states) {
        if (state !is UiState.ActingAt) current = state
        main.post { for (l in states) if (l in states) l.onState(state) } // One may remove another.
        Unit
    }

    fun act(action: UiAction) = main.post { actions.forEach { it.onAction(action) } }

    /** Added, but not yet told the current state; they join [states] then, so nothing older comes after it. */
    private val joining = CopyOnWriteArrayList<StateListener>()

    /** [l] is called with the state of now, then with every later one, in order. */
    fun addStateListener(l: StateListener) = synchronized(states) {
        val now = current
        joining.add(l)
        main.post { if (joining.remove(l)) { states.add(l); l.onState(now) } }
        Unit
    }
    fun removeStateListener(l: StateListener) { joining.remove(l); states.remove(l) }
    fun addActionListener(l: ActionListener) = actions.add(l)
    fun removeActionListener(l: ActionListener) = actions.remove(l)
}
