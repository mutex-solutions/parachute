package dev.parachute.android.assist

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import dev.parachute.android.MainActivity
import dev.parachute.android.R
import dev.parachute.android.PillMenuActivity
import dev.parachute.android.SettingsActivity
import dev.parachute.android.SettingsStore
import dev.parachute.android.Speaker
import dev.parachute.android.TaskRunner
import dev.parachute.android.VoiceTiming
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import dev.parachute.android.voice.VoiceInput
import org.json.JSONObject
import java.io.File

/**
 * The persistent assistant session. One opening (assistant gesture, Quick Settings tile, the app's button, the
 * launcher shortcut) starts this foreground service; it stays up, with the pill on top of every app, until the user
 * dismisses it.
 *
 * It owns voice input outside any activity: it listens, publishes what it hears on [UiBus], starts the task through
 * [TaskRunner], and listens again when the task ends, so the next request needs no tap. Talking while Parachute
 * speaks stops the speech (barge-in). It draws nothing itself: the overlay listens to [UiBus].
 *
 * Main thread only.
 */
class AssistantService : Service(), TaskRunner.Listener {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var voice: VoiceInput
    private var partial = ""
    private var level = 0f
    private var lastLevelAt = 0L

    /** Until this time (uptime ms) a result stays on the pill: listening goes on, but silently. */
    private var quietUntil = 0L

    /** The last time the user did something; listening stops (the pill stays) after [IDLE_AFTER_MS] without it. */
    private var lastActivityAt = 0L
    private var opened = false
    private var prewarmedAt = -PREWARM_EVERY_MS
    private var bargeInOn = true

    private val actions = UiBus.ActionListener { onAction(it) }

    /** The question in the card's own words: the thing first when it is known ("Call “Mum”?"), else the control. */
    private fun question(state: UiState.Approval): String {
        val control = state.action.removePrefix("click ").trim().trim('"', '“', '”')
        val subject = state.subject.trim()
        return if (subject.isNotEmpty() && ' ' !in control) "${control.replaceFirstChar { it.uppercase() }} “$subject”?" else "Tap “$control”?"
    }

    /** The notification mirrors the pill: headline = what happens now, second line = the task and its step. */
    private val states = UiBus.StateListener { state ->
        val mic = "The microphone is on until you close it"
        val (title, text) = when (state) {
            is UiState.Listening -> "Listening" to mic
            is UiState.Heard -> "On it" to state.text
            is UiState.Plan -> "Shall I start?" to state.summary
            is UiState.Approval -> question(state) to "Answer on the pill. No answer means no."
            is UiState.Working -> (if (state.step.isBlank()) "Thinking" else "Working · ${state.step}") to (state.title + when (state.stepsDone) { 0 -> ""; 1 -> " · 1 step done"; else -> " · ${state.stepsDone} steps done" })
            is UiState.Done -> when {
                state.ok -> "Done" to state.result
                state.result.startsWith("Stopped") -> "Stopped" to "Ready for another request"
                state.result.startsWith("Cancelled") -> "Cancelled" to "Nothing was changed"
                else -> "Not done" to state.result.removePrefix("Not done.").trim()
            }
            is UiState.Error -> dev.parachute.android.app.Problems.split(state.message)
            else -> "Parachute is open" to "Tap the pill to talk"
        }
        // A result does not close the microphone: the title says so, next to the system's green chip.
        val still = if (state is UiState.Done && !TaskRunner.running && granted() && SettingsStore(this).load().keepListening) " · still listening" else ""
        val approval = (state as? UiState.Approval)?.id
        val key = "$title$still\n$text"
        if (key != shownTitle && live === this && state !is UiState.Hidden && state !is UiState.ActingAt) {
            shownTitle = key
            // The refusal is named after the control ("Don't call"), as on the pill.
            val control = (state as? UiState.Approval)?.action?.let { Regex("[\"“]([^\"”]{1,18})[\"”]").find(it)?.groupValues?.get(1) }
            val refuse = if (control != null) "Don't ${control.lowercase()}" else "Don't do it"
            val n = notification(this, title.take(60) + still, text.take(120), TaskRunner.running, approval, refuse, state is UiState.Plan)
            shownNotification = n
            runCatching { getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, n) }
            ParachuteTile.refresh(this)
        }
    }
    private var shownTitle = ""
    private var shownNotification: Notification? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        voice = VoiceInput(this, ::onVoiceState, ::onHeard, ::onLevel)
        UiBus.addActionListener(actions)
        UiBus.addStateListener(states)
        TaskRunner.addListener(this)
        Speaker.warm(this)
        live = this
        notifyChanged(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        foreground()
        when (intent?.action) {
            ACTION_CLOSE -> { dismiss(); return START_NOT_STICKY }
            ACTION_STOP -> { PlanCheck.answer(false); TaskRunner.stop(); if (!opened) dismiss(); return START_NOT_STICKY }
            // From an old notification, with no session open: there is nothing to refuse and nothing to keep open.
            ACTION_DENY -> { if (opened) UiBus.act(UiAction.Answer(intent.getLongExtra("id", 0), false)) else dismiss(); return START_NOT_STICKY }
            ACTION_TASK -> {
                open(listen = false)
                intent.getStringExtra(EXTRA_TEXT)?.let { startTask(it, null) }
            }
            else -> {
                Log.i(TAG, "open from ${intent?.getStringExtra(EXTRA_SOURCE) ?: "?"}")
                // A second opening while it listens is "I am done talking"; otherwise it (re)starts listening.
                if (voice.listening && !quiet() && testAudio == null) voice.stop() else open(listen = true)
            }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        UiBus.removeActionListener(actions)
        UiBus.removeStateListener(states)
        TaskRunner.removeListener(this)
        voice.cancel()
        main.removeCallbacksAndMessages(null)
        if (live === this) live = null
        if (UiBus.current !is UiState.Hidden) UiBus.publish(UiState.Hidden)
        notifyChanged(this)
        super.onDestroy()
    }

    private fun granted() = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    /** Every start must reach startForeground. The microphone type needs the permission; without it, special use. */
    private fun foreground() {
        channel(this)
        try {
            val type = when {
                // Also needed on Android 11 to 13: without the type the microphone gives silence behind other apps.
                granted() -> ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
                Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE -> 0
                else -> ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
            }
            // An open session keeps what its notification says now.
            val n = shownNotification ?: notification(this, "Parachute is open", "Tap the pill to talk", TaskRunner.running, null)
            shownNotification = n
            startForeground(NOTIFICATION_ID, n, type)
        } catch (e: Exception) {
            Log.w(TAG, "foreground refused: ${e.javaClass.simpleName}")
        }
    }

    private fun open(listen: Boolean) {
        lastActivityAt = SystemClock.uptimeMillis()
        if (!opened) {
            opened = true
            UiBus.publish(UiState.Idle)
        }
        if (listen && !TaskRunner.running) listen()
    }

    // ---- listening ---------------------------------------------------------------------------------------------

    /** Opens the microphone for one request. [quietMs]: keep what the pill shows for this long unless speech starts. */
    private fun listen(quietMs: Long = 0) {
        if (busy()) return
        val settings = SettingsStore(this).load()
        bargeInOn = settings.bargeIn
        if (!bargeInOn && Speaker.speaking != null && !PlanCheck.pending) {
            // Barge-in is off: the microphone opens when Parachute has finished speaking.
            main.postDelayed({ if (live === this && !voice.listening && UiBus.current !is UiState.Error) listen(quietMs) }, 300)
            return
        }
        val audio = testAudio
        testAudio = null
        if (audio == null && !granted()) {
            // A plan can still be answered by a tap: its card stays.
            if (PlanCheck.pending) return
            UiBus.publish(UiState.Error("Allow the microphone to talk to Parachute."))
            startActivity(Intent(this, TalkActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            return
        }
        partial = if (held.isBlank()) "" else "$held…"
        level = 0f
        quietUntil = if (quietMs > 0) SystemClock.uptimeMillis() + quietMs else 0
        // Open the model connections while the user speaks, but not on every silent restart of the microphone.
        val now = SystemClock.uptimeMillis()
        if (now - prewarmedAt > PREWARM_EVERY_MS) {
            prewarmedAt = now
            TaskRunner.prewarm(this)
        }
        listeningSince = now
        voice.start(settings, audio)
        main.removeCallbacks(silence)
        main.postDelayed(silence, IDLE_AFTER_MS)
        // Under a result the pill does not change when the microphone opens: tell the tile and Home.
        notifyChanged(this)
    }

    /** When the microphone was opened for this turn (uptime ms). */
    private var listeningSince = 0L

    /** Closes the microphone after [IDLE_AFTER_MS] without a word, also when the recognizer itself never gives up. */
    private val silence = object : Runnable {
        override fun run() {
            if (!voice.listening || PlanCheck.pending) return
            val left = maxOf(lastActivityAt, listeningSince) + IDLE_AFTER_MS - SystemClock.uptimeMillis()
            if (left > 0) { main.postDelayed(this, left); return }
            Log.i(TAG, "nothing was said; the microphone closes")
            voice.cancel()
            if (UiBus.current is UiState.Listening) UiBus.publish(UiState.Idle)
        }
    }

    /** The answer to a plan is in: the microphone was open for it only. Safe from any thread. */
    fun planAnswered() = main.post { if (!PlanCheck.pending) voice.cancel() }

    /** A task is acting: the microphone stays closed, except for the yes or no to a plan. */
    private fun busy() = TaskRunner.running && !PlanCheck.pending

    /** Opens the microphone for the spoken answer to a plan ([PlanCheck]). Safe from any thread. */
    fun listenForAnswer() = main.post { if (live === this && !voice.listening) listen() }

    /** Test hook (debug receiver): drop the current listen and listen again now, with [testAudio] if set. */
    fun listenNow() = main.post { if (live === this && !busy()) { voice.cancel(); listen() } }

    private fun quiet() = SystemClock.uptimeMillis() < quietUntil

    private fun publishListening() {
        if (voice.listening && !quiet() && !TaskRunner.running) UiBus.publish(UiState.Listening(level, partial))
    }

    private fun onLevel(value: Float) {
        level = value
        val now = SystemClock.uptimeMillis()
        if (now - lastLevelAt >= LEVEL_EVERY_MS) {
            lastLevelAt = now
            publishListening()
        }
    }

    /**
     * The user started talking: stop Parachute's own speech. Loudness alone cannot tell the user from the
     * loudspeaker, so it takes [words], and words that are just the echo of the line being spoken do not count.
     */
    private fun bargeIn(words: String) {
        val line = Speaker.speaking ?: return
        if (!bargeInOn) return
        if (Echo.isEcho(words, line)) return
        Log.i(TAG, "barge-in: speech stops")
        Speaker.stop()
    }

    private fun onVoiceState(state: VoiceInput.State, text: String) {
        when (state) {
            VoiceInput.State.LISTENING -> {
                // Our own recorder has no words before the end, only that speech began: the rest is coming.
                if (text == "…") {
                    lastActivityAt = SystemClock.uptimeMillis()
                    if (held.isNotBlank()) { main.removeCallbacks(runHeld); main.postDelayed(runHeld, REST_MAX_MS); restBegan = true }
                }
                val words = text.takeUnless { it == "Listening…" || it == "…" }.orEmpty()
                if (words.isNotBlank() && !Echo.isEcho(words, Speaker.speaking ?: recentLine())) {
                    partial = if (held.isBlank()) words else "$held $words"
                    // The rest of an unfinished sentence is coming: the wait starts again.
                    if (held.isNotBlank()) { main.removeCallbacks(runHeld); main.postDelayed(runHeld, heldWaitMs + 1500) }
                    quietUntil = 0
                    lastActivityAt = SystemClock.uptimeMillis()
                    bargeIn(words)
                }
                publishListening()
            }
            VoiceInput.State.TRANSCRIBING -> publishListening()
            VoiceInput.State.ERROR -> onVoiceError(text)
            VoiceInput.State.IDLE -> Unit
        }
    }

    /** The line Parachute had just finished speaking at [at] (uptime ms), whose tail the microphone may still deliver. */
    private fun recentLine(at: Long = SystemClock.uptimeMillis()): String =
        if (at - Speaker.lastSaidEndedAt < ECHO_TAIL_MS) Speaker.lastSaid else ""

    private fun onVoiceError(message: String) {
        val nothingHeard = message.startsWith("Didn't")
        val now = SystemClock.uptimeMillis()
        restNotComing()
        when {
            PlanCheck.pending -> listenLater(300)
            // The rest of an unfinished sentence did not come: the timer runs what there is; keep the microphone open.
            held.isNotBlank() -> if (nothingHeard) listenLater(150)
            // Silence is not an error in an open session: keep listening for a while, then rest (the pill stays).
            nothingHeard && now - lastActivityAt < IDLE_AFTER_MS -> listenLater(250, keepQuiet = true)
            nothingHeard -> if (!quiet()) UiBus.publish(UiState.Idle) else main.postDelayed({ if (!voice.listening && !TaskRunner.running) UiBus.publish(UiState.Idle) }, quietUntil - now)
            else -> {
                val shown = UiState.Error(message)
                UiBus.publish(shown)
                main.postDelayed({ if (!voice.listening && !TaskRunner.running && UiBus.current === shown) UiBus.publish(UiState.Idle) }, errorShownMs(message))
            }
        }
    }

    /** Listens again after [delayMs]. [keepQuiet]: what the pill shows (a result) stays until [quietUntil]. */
    private fun listenLater(delayMs: Long, keepQuiet: Boolean = false) {
        main.postDelayed({
            // A problem that came up meanwhile stays on the pill until the user acts on it.
            if (live === this && !voice.listening && !busy() && UiBus.current !is UiState.Error) {
                listen(if (keepQuiet) (quietUntil - SystemClock.uptimeMillis()).coerceAtLeast(0) else 0)
            }
        }, delayMs)
    }

    private fun onHeard(text: String, timing: VoiceTiming) {
        lastActivityAt = SystemClock.uptimeMillis()
        // By when it was said, not when the text came: a transcript can take seconds.
        if (Echo.isEcho(text, Speaker.speaking ?: recentLine(timing.lastVoiceAt))) {
            Log.i(TAG, "heard only my own voice; listening again")
            restNotComing()
            listenLater(200, keepQuiet = true)
            return
        }
        Speaker.stop()
        if (PlanCheck.pending) {
            // "Yes", "no", or a change in the user's words: the core reads it (and plans again after a change).
            PlanCheck.said(text)
            return
        }
        // Smart end of turn: "open the clock and" is not a request yet. Keep it, listen on, and join what comes.
        val whole = if (held.isBlank()) text else "$held $text"
        val settings = SettingsStore(this).load()
        val wait = if (settings.smartTurn && joins < MAX_JOINS) Turn.waitFor(whole, settings.turn) else 0
        main.removeCallbacks(runHeld)
        restBegan = false
        if (wait > 0) {
            Log.i(TAG, "unfinished sentence (${whole.length} chars): waiting up to $wait ms for the rest")
            held = whole
            heldTiming = timing
            heldWaitMs = wait.toLong()
            joins++
            partial = "$whole…"
            UiBus.publish(UiState.Listening(level, partial))
            listenLater(0)
            main.postDelayed(runHeld, heldWaitMs)
            return
        }
        forgetHeld()
        UiBus.publish(UiState.Heard(whole))
        startTask(whole, timing)
    }

    /** The words of a sentence that was not finished when the recognizer ended the turn, and how long to wait. */
    private var held = ""
    private var heldTiming: VoiceTiming? = null
    private var heldWaitMs = 0L
    private var joins = 0

    /** Speech began while a sentence was held: [runHeld] waits for its words. */
    private var restBegan = false

    /** What began was not the rest of the sentence: the short wait runs again. */
    private fun restNotComing() {
        if (!restBegan) return
        restBegan = false
        main.removeCallbacks(runHeld)
        main.postDelayed(runHeld, heldWaitMs)
    }

    private fun forgetHeld() {
        restBegan = false
        main.removeCallbacks(runHeld)
        held = ""
        heldTiming = null
        joins = 0
    }

    /** Nothing more came in time: run what there is. */
    private val runHeld = Runnable {
        val text = held
        val timing = heldTiming
        forgetHeld()
        if (text.isNotBlank() && live === this && !TaskRunner.running) {
            UiBus.publish(UiState.Heard(text))
            startTask(text, timing)
        }
    }

    /** Test hook (debug receiver): [text] as if the recognizer had just delivered it. */
    fun heardForTest(text: String) = main.post { if (live === this) onHeard(text, SystemClock.uptimeMillis().let { VoiceTiming("test", it, it, it) }) }

    // ---- tasks -------------------------------------------------------------------------------------------------

    private fun startTask(text: String, timing: VoiceTiming?) {
        // One task at a time: the running one, or its waiting plan, keeps the pill and the microphone.
        if (TaskRunner.running) return
        forgetHeld()
        voice.cancel()
        if (!TaskRunner.start(this, text, timing)) {
            // The setup is incomplete, or a task is already running: say why, in the runner's own words.
            val why = TaskRunner.lines().lastOrNull() ?: "Could not start."
            // Without the accessibility service there is no pill to say it on, or to close the session with.
            if (com.phoneuse.service.PhoneUseAccessibilityService.instance == null) { toast(this, why); dismiss(); return }
            val shown = UiState.Error(why)
            UiBus.publish(shown)
            // A problem the user has to fix (no key, no connection) stays until they tap or close the pill.
            if (!dev.parachute.android.app.Problems.isLine(why)) main.postDelayed({ if (UiBus.current === shown && !TaskRunner.running) UiBus.publish(UiState.Idle) }, errorShownMs(why))
        }
    }

    override fun onRunning(running: Boolean) {
        shownTitle = "" // The Stop action comes and goes with the task: draw the notification again.
        states.onState(UiBus.current)
        ParachuteTile.refresh(this)
        if (running) {
            voice.cancel()
            return
        }
        lastActivityAt = SystemClock.uptimeMillis()
        // It could not even start working (no connection, the key was refused): the reason stays on the pill until
        // the user taps it or closes it. Listening again at once would only run into the same wall.
        if (UiBus.current is UiState.Error) return
        // The task ended. The overlay shows the result; listen for the next request under it (and for barge-in
        // while the result is spoken), and take the pill back to Listening after a moment.
        if (SettingsStore(this).load().keepListening) {
            quietUntil = SystemClock.uptimeMillis() + RESULT_SHOWN_MS
            listenLater(RESULT_BEFORE_LISTEN_MS, keepQuiet = true)
            main.postDelayed({ publishListening() }, RESULT_SHOWN_MS + 50)
        } else {
            val shown = UiBus.current
            main.postDelayed({ if (!voice.listening && !TaskRunner.running && UiBus.current === shown) UiBus.publish(UiState.Idle) }, RESULT_SHOWN_MS)
        }
    }

    override fun onResult(result: JSONObject) {
        // The report of a task can come seconds after its end: by then the pill may belong to the next one.
        if (TaskRunner.running) return
        // The app without the new overlay (or with accessibility off) still gets a state for the end of the run.
        val now = UiBus.current
        if (now is UiState.Heard || now is UiState.Working) {
            UiBus.publish(UiState.Done(result.optBoolean("ok"), result.optString("text").ifBlank { if (result.optBoolean("ok")) "Done." else "Not finished." }))
        }
    }

    // ---- the user's choices on the pill ------------------------------------------------------------------------

    private fun onAction(action: UiAction) {
        lastActivityAt = SystemClock.uptimeMillis()
        when (action) {
            UiAction.TapToTalk -> when {
                TaskRunner.running -> Unit
                voice.listening && !quiet() -> { voice.stop() }
                else -> { Speaker.stop(); listen() }
            }
            UiAction.Fix -> {
                val p = (UiBus.current as? UiState.Error)?.message?.let { dev.parachute.android.app.Problems.split(it).first }.orEmpty()
                val to = when (p) {
                    in dev.parachute.android.app.Problems.toModel ->
                        Intent(this, dev.parachute.android.SettingsActivity::class.java).putExtra("page", "model")
                    "Accessibility is off" -> Intent(this, dev.parachute.android.OnboardingActivity::class.java)
                    else -> null
                }
                if (to != null) { startActivity(to.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); UiBus.publish(UiState.Idle) } else { Speaker.stop(); listen() }
            }
            UiAction.Stop -> { PlanCheck.answer(false); TaskRunner.stop() }
            UiAction.Dismiss -> dismiss()
            // Holding the pill's mark opens its menu: Settings, Self-test, Help, Close.
            UiAction.OpenSettings -> startActivity(Intent(this, PillMenuActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            is UiAction.PlanAnswer -> PlanCheck.answer(action.go)
            is UiAction.Answer -> Unit // The approval is answered by whoever asked (TaskRunner's host).
        }
    }

    private fun dismiss() {
        Log.i(TAG, "dismissed")
        PlanCheck.answer(false)
        forgetHeld()
        TaskRunner.stop()
        Speaker.stop()
        voice.cancel()
        main.removeCallbacksAndMessages(null)
        UiBus.publish(UiState.Hidden)
        if (live === this) live = null
        notifyChanged(this)
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    companion object {
        private const val TAG = "ParachuteAssistant"
        private const val CHANNEL = "assistant"
        private const val NOTIFICATION_ID = 3

        /**
         * The open session's notification (id and content), for the task service to hold as its own foreground
         * notification: one notification for Parachute, not two. Null when no session is open.
         */
        fun sharedNotification(): Pair<Int, Notification>? = live?.shownNotification?.let { NOTIFICATION_ID to it }
        const val ACTION_OPEN = "dev.parachute.android.assist.OPEN"
        const val ACTION_CLOSE = "dev.parachute.android.assist.CLOSE"
        const val ACTION_STOP = "dev.parachute.android.assist.STOP"
        /** Refuses the open question (the "id" extra is the approval's id). */
        const val ACTION_DENY = "dev.parachute.android.assist.DENY"
        const val ACTION_TASK = "dev.parachute.android.assist.TASK"
        const val EXTRA_SOURCE = "source"
        const val EXTRA_TEXT = "text"

        /** Levels are published at most this often: enough for a smooth meter, cheap for the overlay. */
        private const val LEVEL_EVERY_MS = 66L
        private const val ECHO_TAIL_MS = 1_500L

        /** A result stays on the pill this long before it goes back to Listening. */
        private const val RESULT_SHOWN_MS = 6_000L
        private const val RESULT_BEFORE_LISTEN_MS = 400L

        /** An error stays long enough to be read: 4 s and 40 ms for each character, at most 10 s (as on the desktop). */
        private fun errorShownMs(text: String): Long = (4_000L + 40L * text.length).coerceAtMost(10_000L)

        /** An unfinished sentence is joined with what follows at most this many times. */
        private const val MAX_JOINS = 2

        /** The longest the rest of an unfinished sentence may take once speech began: a recording and its transcript. */
        private const val REST_MAX_MS = 45_000L

        private const val PREWARM_EVERY_MS = 50_000L

        /** Without a word for this long, the microphone closes; the pill stays and a tap listens again. */
        private const val IDLE_AFTER_MS = 45_000L

        /** The open session, or null. */
        @Volatile var live: AssistantService? = null
            private set
        val isOpen: Boolean get() = live != null

        /** True while the open session has the microphone on. An open session also rests: then a tap wakes it. */
        val hears: Boolean get() = live?.let { it::voice.isInitialized && it.voice.listening } == true

        /** A WAV file used in place of the microphone for the next listen. Set only by the debug build's receiver. */
        @Volatile var testAudio: File? = null

        /** Called when the session opens or closes (the Quick Settings tile and the app's home screen listen). */
        @Volatile var onChanged: MutableList<() -> Unit> = java.util.concurrent.CopyOnWriteArrayList()

        private fun notifyChanged(context: Context) {
            onChanged.forEach { runCatching { it() } }
            ParachuteTile.refresh(context)
        }

        /**
         * Opens the session (or, if it is open, listens again). Must be called while the app may start a
         * foreground service: from an activity on screen, the assistant session, or the tile's trampoline.
         */
        fun open(context: Context, source: String) = start(context, Intent(context, AssistantService::class.java).setAction(ACTION_OPEN).putExtra(EXTRA_SOURCE, source))

        /**
         * Runs a typed task inside the session, so the pill and the follow-up listening are the same as for a spoken
         * one. False when it was not taken: a task is still running (a short message says so).
         */
        fun task(context: Context, text: String): Boolean {
            if (TaskRunner.running) {
                toast(context, "I'm still working on the last request.")
                return false
            }
            return start(context, Intent(context, AssistantService::class.java).setAction(ACTION_TASK).putExtra(EXTRA_TEXT, text))
        }

        /** Closes the open session, if any. Main thread only. */
        fun close() { live?.dismiss() }

        /** The accessibility service was switched off: the pill and its Stop are gone, so the session and the task end. */
        fun accessibilityLost() {
            PlanCheck.answer(false)
            TaskRunner.stop()
            Handler(Looper.getMainLooper()).post { if (com.phoneuse.service.PhoneUseAccessibilityService.instance == null) close() }
        }

        private fun toast(context: Context, text: String) =
            android.widget.Toast.makeText(context.applicationContext, text, android.widget.Toast.LENGTH_LONG).show()

        private fun start(context: Context, intent: Intent): Boolean = try {
            context.startForegroundService(intent)
            true
        } catch (e: Exception) {
            Log.w(TAG, "session not started: ${e.javaClass.simpleName}")
            false
        }

        private fun channel(c: Context) = c.getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, "Assistant", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Shown while Parachute is open and may listen"
                setShowBadge(false)
            },
        )

        /**
         * Quiet and ongoing; a tap opens the app. Actions follow the state: working = Stop; a question =
         * Show, Don't (never a yes from the shade); otherwise Close.
         */
        private fun notification(
            c: Context, title: String, text: String, working: Boolean, approval: Long?, refuse: String = "Don't do it", plan: Boolean = false,
        ): Notification {
            val open = PendingIntent.getActivity(c, 10, Intent(c, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
            fun service(code: Int, action: String, id: Long = 0) = PendingIntent.getService(
                c, code, Intent(c, AssistantService::class.java).setAction(action).putExtra("id", id), PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            val b = Notification.Builder(c, CHANNEL).setSmallIcon(R.drawable.ic_parachute_small)
                .setContentTitle(title).setContentText(text)
                // A plan or an answer is longer than one line: pulled open, all of it can be read.
                .setStyle(Notification.BigTextStyle().bigText(text))
                .setColor(c.getColor(R.color.primary)).setShowWhen(false).setCategory(Notification.CATEGORY_SERVICE)
                .setOngoing(true).setOnlyAlertOnce(true).setContentIntent(open)
            // Shown at once, not after the ten seconds Android otherwise waits: Stop has to be there from the start.
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) b.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            fun action(label: String, intent: PendingIntent) = b.addAction(Notification.Action.Builder(null, label, intent).build())
            when {
                // A risky step is never allowed from the shade: Show brings the question, or it is refused here.
                approval != null -> { action("Show", open); action(refuse, service(13, ACTION_DENY, approval)) }
                // A waiting plan: Cancel refuses it (Stop does that); starting it is done on the pill or by voice.
                plan -> { action("Cancel", service(12, ACTION_STOP)); action("Show", open) }
                working -> { action("Stop", service(12, ACTION_STOP)); action("Show", open) }
                else -> action("Close", service(11, ACTION_CLOSE))
            }
            return b.build()
        }
    }
}
