package dev.parachute.android

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import org.json.JSONArray
import org.json.JSONObject
import dev.parachute.android.ui.UiAction
import dev.parachute.android.app.Problems
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.CopyOnWriteArraySet
import kotlin.concurrent.thread

/** When the words of a spoken task ended and when their text was ready (uptime milliseconds). */
data class VoiceTiming(
    val engine: String,
    /** The last moment speech was heard. */
    val lastVoiceAt: Long,
    /** When the recognizer decided the speaker had finished. */
    val endpointAt: Long,
    val transcriptAt: Long,
    /**
     * Why these words cannot allow a risky step, or "" when they can: `partial` (the recognizer gave no final text),
     * `faint` (barely audible), `unsure` (the recognizer's own low confidence). A no or a stop counts all the same.
     */
    val doubt: String = "",
)

/**
 * Runs one task at a time through the Rust core on a worker thread, and tells the UI, the notification and the
 * pill (through [UiBus]: Working, Approval, Done, Error) what happens. The pill's Stop and its approval answers
 * come back the same way. It lives as long as the process, so a run survives the activity going to the back.
 */
object TaskRunner {
    interface Listener {
        fun onLine(line: String) {}
        fun onRunning(running: Boolean) {}
        fun onResult(result: JSONObject) {}
    }

    private const val TAG = "Parachute"
    private const val ACK = "On it."
    private const val MAX_LINES = 400
    private val ACTIONS = setOf("click", "set_text", "append_text", "delete_last", "focus", "global", "scroll", "launch", "open_uri")

    private val main = Handler(Looper.getMainLooper())
    private val listeners = CopyOnWriteArraySet<Listener>()
    private val log = ArrayList<String>()
    private var nextId = 1L

    @Volatile private var runningId = 0L
    @Volatile private var stopped = false

    /** What the pill says after the user's Stop (the pill draws this one without a warning sign). */
    private const val STOPPED = "Stopped."

    /** How long a risky step waits for the user's answer on the pill. No answer means no. */
    private const val APPROVAL_MS = 20_000L
    private val SENDS = setOf("send", "reply")
    private const val MAX_STEP = 36

    /** "Delete" -> "deleted", for saying what did not happen to the thing when a risky step is refused. */
    private val PAST = mapOf(
        "delete" to "deleted", "remove" to "removed", "send" to "sent", "erase" to "erased", "clear" to "cleared",
        "reset" to "reset", "uninstall" to "uninstalled", "pay" to "paid", "buy" to "bought", "order" to "ordered",
        "post" to "posted", "publish" to "published", "submit" to "submitted", "share" to "shared", "call" to "called",
        "book" to "booked", "install" to "installed", "discard" to "discarded", "archive" to "archived",
        "block" to "blocked", "cancel" to "cancelled", "sign out" to "signed out", "log out" to "logged out",
    )

    /** The first words of [phrase], once they are done. */
    private val DONE_VERBS = mapOf(
        "Opening" to "Opened", "Tapping" to "Tapped", "Holding" to "Held", "Typing" to "Typed", "Selecting" to "Selected",
        "Scrolling" to "Scrolled", "Confirming" to "Confirmed", "Looking" to "Looked", "Going" to "Went",
        "Pressing" to "Pressed", "Trying" to "Tried", "Checking" to "Checked",
    )

    /** What the pill shows while the task runs. */
    @Volatile private var title = ""
    @Volatile private var step = ""
    @Volatile private var stepsDone = 0
    @Volatile private var startedAt = 0L

    /**
     * The question the pill is showing; the first [Pending.answer] counts (the tap, the voice, Stop or the time-out).
     * But until the step is let go ([Pending.close]) a no takes back a yes.
     */
    private class Pending(val id: Long) {
        val latch = CountDownLatch(1)
        @Volatile var allowed = false
        /** False when the question ended without a clear answer: that is not a no the user said. */
        @Volatile var clear = true
        @Synchronized fun answer(yes: Boolean, clear: Boolean = true) {
            if (latch.count > 0) { allowed = yes; this.clear = clear; latch.countDown() }
            else if (!yes && clear && !closed) allowed = false
        }
        /** Something was said before the yes and could not be read: it counts no more, and nobody said no. */
        @Synchronized fun takeBack() { if (allowed && !closed) { allowed = false; clear = false } }
        private var closed = false
        /** The last word: nothing said later changes it. */
        @Synchronized fun close(): Boolean { closed = true; return allowed }
    }
    @Volatile private var pending: Pending? = null
    /** Why the last risky step of this task did not happen, in the pill's words; null when none was refused. */
    @Volatile private var refusal: String? = null
    /** What the last task ended with an offer of ("Want me to try again?"); the session reads the next words against it. */
    @Volatile var offer: dev.parachute.android.assist.Spoken.Offer? = null
    private const val OFFER_MS = 60_000L
    /** The user said (or tapped) no; false when nobody answered. */
    @Volatile private var refusedBySaying = false
    private var nextApproval = 1L
    @Volatile private var wired = false

    /**
     * Listens to the pill's buttons: Stop stops the task, an approval answer goes to the waiting step. Dismiss
     * also stops a running task and hides the pill (the assistant session may do more with it). Idempotent.
     */
    @Synchronized
    fun wireUi() {
        if (wired) return
        wired = true
        UiBus.addActionListener { action ->
            when (action) {
                is UiAction.Stop -> stop()
                is UiAction.Answer -> pending?.takeIf { it.id == action.approvalId }?.answer(action.allow)
                is UiAction.Dismiss -> { stop(); UiBus.publish(UiState.Hidden) }
                else -> Unit
            }
        }
    }

    private fun publishWorking() {
        if (running && !stopped) UiBus.publish(UiState.Working(title, step, stepsDone, startedAt))
    }

    /**
     * Turns a progress line of the core into what the pill shows: what the agent is doing now, as a short "-ing"
     * phrase built from the step it ran (never from the model's own sentence), and how many steps are done.
     */
    private fun follow(line: String) {
        val t = line.trim()
        when {
            // The model's own sentence for its segment is an order to itself: never shown, never said.
            t.startsWith("segment ") || t.startsWith("plan ") -> return
            // Live lines: what the core is doing this moment (a model call, a step, a wait), before it is done.
            t.startsWith("status: ") -> step = when (val now = t.removePrefix("status: ").trim()) {
                // Before the first action nothing is being done yet: no step, so the edge glow stays off.
                "Thinking", "Planning the next step" -> if (step.isBlank()) "" else "Planning…"
                // One word for one thing: on a phone it taps.
                else -> if (now.startsWith("Clicking ")) "Tapping “${now.removePrefix("Clicking ")}”" 
                    // "Pressing PageDown" is a key's name; the pill says what it does.
                    else if (now.startsWith("Pressing ")) phrase("key ${now.removePrefix("Pressing ")}") ?: now
                    else now
            }
            t.startsWith("-> ") -> if (t.contains("FAILED")) step = "Trying another way" else return
            t.startsWith("check") -> step = "Checking the result"
            line.startsWith("  ") && t.contains(" ok") -> { stepsDone += 1; phrase(t.substringBefore(" ok"))?.let { step = it } }
            else -> return
        }
        publishWorking()
    }

    /** "click #35 text \"Display & touch\"" -> Tapping “Display & touch”. Null for steps with nothing to say. */
    private fun phrase(did: String, max: Int = MAX_STEP): String? {
        val verb = did.substringBefore(' ')
        val rest = did.substringAfter(' ', "").trim()
        val named = Regex("\"([^\"]+)\"").find(rest)?.groupValues?.get(1)?.trim()
        fun on(word: String) = if (named.isNullOrEmpty()) word else "$word “$named”"
        val text = when (verb) {
            "open", "switch" -> if (rest.isEmpty()) "Opening the app" else "Opening $rest"
            "click" -> on("Tapping")
            "longclick" -> on("Holding")
            "set_value", "type" -> if (named.isNullOrEmpty()) "Typing" else "Typing in “$named”"
            "focus" -> on("Selecting")
            "scroll", "scrollforward", "scrollbackward" -> "Scrolling"
            "key" -> when (rest.lowercase()) {
                "pagedown" -> "Scrolling down"
                "pageup" -> "Scrolling up"
                "pageleft", "pageright" -> "Scrolling sideways"
                "enter" -> "Confirming"
                "recents" -> "Looking at open apps"
                "notifications" -> "Opening notifications"
                "back", "escape" -> "Going back"
                "home" -> "Going to the home screen"
                else -> "Pressing $rest"
            }
            else -> return null
        }
        return if (text.length <= max) text else text.take(max - 1).trimEnd() + "…" + (if (text.endsWith("”")) "”" else "")
    }

    val running: Boolean get() = runningId != 0L

    /** The user's Stop has come; no step of this task runs any more. */
    val stopping: Boolean get() = stopped

    /** The lines of the current or last run. */
    fun lines(): List<String> = synchronized(log) { ArrayList(log) }

    /** What the last run did, one plain phrase per step ("Opened Settings", "Scrolled down · 3 times"). */
    fun steps(): List<String> {
        val did = lines().mapNotNull { line ->
            val t = line.trim()
            when {
                t.startsWith("-> ") && t.contains("FAILED") -> "Trying another way"
                t.startsWith("check") -> "Checking the result"
                line.startsWith("  ") && t.contains(" ok") -> phrase(t.substringBefore(" ok"), max = 80)
                else -> null
            }
        }
        val counted = ArrayList<Pair<String, Int>>()
        for (doing in did) {
            // It is over: "Opening Settings" reads as "Opened Settings".
            val verb = doing.substringBefore(' ')
            val d = (DONE_VERBS[verb] ?: verb) + doing.removePrefix(verb)
            val last = counted.lastOrNull()
            if (last?.first == d) counted[counted.size - 1] = d to last.second + 1 else counted.add(d to 1)
        }
        return counted.map { (what, n) -> if (n == 1) what else "$what · $n times" }
    }

    fun addListener(l: Listener) { listeners.add(l) }
    fun removeListener(l: Listener) { listeners.remove(l) }

    /** Starts [task]. False when another task is running or the setup is incomplete (a line says why). */
    @Synchronized
    /**
     * Opens the model and checker connections while the user is still speaking, so the task's first
     * call does not pay for them. Runs on its own thread and returns at once; failures only lose the head start.
     */
    fun prewarm(context: Context) {
        val settings = SettingsStore(context.applicationContext).load()
        if (settings.key.isBlank() || settings.model.isBlank()) return
        thread(name = "parachute-prewarm") {
            val request = JSONObject().put("op", "prewarm").put("settings", settings.forCore())
            val reply = runCatching { Core.nativeRun(NoHost, request.toString()) }.getOrNull()
            val ok = runCatching { JSONObject(reply.orEmpty()).optBoolean("ok") }.getOrDefault(false)
            Diag.log(TAG, if (ok) "prewarm ok" else "prewarm failed", "prewarm: $reply")
        }
    }

    /** A host for requests that never call back into the app. */
    private object NoHost : Host {
        override fun call(method: String, argsJson: String): String =
            JSONObject().put("ok", false).put("error", "no host").toString()
    }

    /** Debug builds only (set by DebugReceiver): run with streamed steps on or off, for timing tests. */
    @Volatile var testStream: Boolean? = null

    fun start(context: Context, task: String, voice: VoiceTiming? = null): Boolean {
        val app = context.applicationContext
        if (running) return false
        synchronized(log) { log.clear() }
        val settings = SettingsStore(app).load()
        val problem = when {
            task.isBlank() -> "Say or type a task first."
            !settings.ready -> Problems.noKey.line
            com.phoneuse.service.PhoneUseAccessibilityService.instance == null -> Problems.accessOff.line
            // Said at once, not after the model call has timed out.
            !Problems.online(app) && !Problems.onThisPhone(settings.baseUrl) -> Problems.noNetwork.line
            else -> null
        }
        wireUi()
        offer = null
        if (problem != null) {
            line(problem, "not started")
            if (UiBus.current !is UiState.Hidden) UiBus.publish(UiState.Error(problem))
            // A request that could not start is still a request: Home lists it, with the reason and "Run again".
            if (task.isNotBlank()) {
                val result = JSONObject().put("task", shown(task)).put("request", task).put("ok", false).put("stopped", false).put("summary", "").put("text", problem).put("at", System.currentTimeMillis())
                runCatching { History.add(app, result) }
                each { it.onResult(result) }
            }
            return false
        }
        val id = nextId++
        stopped = false // Before the id: a Stop that comes at once must not be undone.
        runningId = id
        val startAt = SystemClock.uptimeMillis()
        line("task: $task", if (voice != null) "task started (voice)" else "task started (text)")
        each { it.onRunning(true) }
        AgentService.start(app)
        title = shown(task).replaceFirstChar { it.uppercase() }.take(80)
        step = ""
        stepsDone = 0
        refusal = null
        startedAt = startAt
        publishWorking()
        var ackAt = 0L
        if (settings.speak) Speaker.say(app, ACK, settings) { ackAt = it }
        thread(name = "parachute-task") {
            val host = TaskHost()
            val request = JSONObject().put("op", "task").put("id", id).put("task", task).put("settings", settings.forCore())
            testStream?.let { request.put("stream", it) }
            val reply = try {
                JSONObject(Core.nativeRun(host, request.toString()))
            } catch (e: Throwable) {
                JSONObject().put("ok", false).put("error", "the core failed: ${e.javaClass.simpleName}")
            }
            finish(app, settings, task, reply, voice, startAt, { ackAt }, host.firstActionAt)
        }
        return true
    }

    /** The request itself: what the user added when asked stands on the lines after it. */
    private fun shown(task: String) = task.trim().lineSequence().first()

    /** The user's Stop, from the app, the notification or the overlay. Safe to call at any time. */
    fun stop() {
        val id = runningId
        if (id == 0L || stopped) return
        stopped = true
        line("stopping…", "stopping")
        Core.nativeCancel(id)
        Speaker.stop()
        pending?.answer(false)
    }

    private fun finish(
        app: Context, settings: AppSettings, task: String, reply: JSONObject, voice: VoiceTiming?,
        startAt: Long, ackAt: () -> Long, firstActionAt: Long,
    ) {
        val endAt = SystemClock.uptimeMillis()
        val outcome = reply.optJSONObject("outcome")
        val ok = outcome?.optBoolean("ok") == true
        // The log's words, for the log only. What is shown and said comes from the core (`Outcome::user_text` and
        // `spoken_text`): an answer or "Done.", never the planner's note for a step.
        val summary = outcome?.optString("summary").orEmpty()
        val error = reply.optString("error").ifBlank { "the core gave no result" }
        val raw = summary.ifBlank { error }
        // The engine's or the provider's error ("model call failed: HTTP 401: {…}") becomes one plain sentence with
        // what to do ([Problems]): more exact than the core's general line, and it names the place to fix it.
        val problem = if (!stopped && (outcome == null || outcome.optString("end") == "model_error" || (!ok && Problems.technical(raw)))) Problems.of(raw) else null
        val failed = problem != null
        // Home says a standing problem until something works again. The model's own "no" to one request is not one.
        if (problem != null && problem.kind != dev.parachute.android.app.Problem.Kind.MODEL_SAID_NO) Problems.remember(app, raw) else if (outcome != null) Problems.remember(app, null)
        val words = Words.of(reply, stopped)
        // A risky step that got no yes: "You said no" and "No answer" are two things, on the pill and in the history.
        val refused = refusal?.takeIf { !ok && !stopped && outcome?.optString("end") == "refused" && "did not approve" in summary }?.let { "Not done. $it" }
        val text = problem?.line ?: refused ?: words.shown
        val mayListen = app.checkSelfPermission(android.Manifest.permission.RECORD_AUDIO) == android.content.pm.PackageManager.PERMISSION_GRANTED
        // Only an open session that keeps listening can hear the answer to an offer.
        offer = reply.optJSONObject("offer")
            ?.takeIf { !stopped && refused == null && settings.keepListening && mayListen && dev.parachute.android.assist.AssistantService.isOpen }
            ?.let { dev.parachute.android.assist.Spoken.Offer(it.optString("kind"), it.optString("question"), task, summary, endAt + OFFER_MS) }
        val spoken = listOfNotNull(
            // The core only knows that it stopped before the step. Names from the screen stay on the pill.
            problem?.let { "I could not finish. ${it.line}" } ?: refused?.let { if (refusedBySaying) "Okay, I won't." else "I got no answer, so I left it." } ?: words.spoken,
            offer?.question?.ifBlank { null },
        ).joinToString(" ")
        line(
            if (ok) "DONE: $text" else if (stopped) "STOPPED" else "NOT DONE: $text",
            if (ok) "done" else if (stopped) "stopped" else "not done (${outcome?.optString("end") ?: "no result"})",
        )
        if (!ok && !stopped && raw.trim() != text) line("why: ${raw.take(300)}")
        AgentService.finish(app, if (ok) "Done" else if (stopped) "Stopped" else "Not done", if (stopped) title else text)
        runningId = 0L
        // Closed by the user: nothing more is shown, and nothing is said.
        val closed = stopped && UiBus.current is UiState.Hidden
        // The pill: unless the user closed it meanwhile, it stays up with the result (Stop goes back to waiting).
        if (UiBus.current !is UiState.Hidden) {
            UiBus.publish(
                when {
                    stopped -> UiState.Done(false, STOPPED)
                    failed || outcome == null -> UiState.Error(text.take(200))
                    else -> UiState.Done(ok, text.take(240), title)
                }.also { shown ->
                    // A good result stays long enough to read, then the pill goes back to waiting; a failure stays
                    // until the user closes it or asks for something else.
                    val stay = when {
                        stopped -> 2_500L
                        shown is UiState.Done && ok -> (4_000L + 40L * text.take(240).length).coerceAtMost(10_000L)
                        else -> 0L
                    }
                    if (stay > 0) main.postDelayed({ if (UiBus.current === shown) UiBus.publish(UiState.Idle) }, stay)
                },
            )
        }
        each { it.onRunning(false) }

        val timing = timing(outcome, voice, startAt, endAt, firstActionAt)
        val result = JSONObject().put("task", shown(task)).put("request", task).put("ok", ok).put("stopped", stopped).put("summary", summary.ifBlank { if (outcome == null) error else "" }).put("text", text)
            .put("model", settings.model).put("timing", timing).put("at", System.currentTimeMillis())
        outcome?.let { result.put("outcome", it) }
        var reported = false
        fun report(resultAudioAt: Long) {
            synchronized(this) { if (reported) return; reported = true }
            ackAt().takeIf { it > 0 }?.let { timing.put("ack_first_audio_ms", it - startAt) }
            if (resultAudioAt > 0) {
                timing.put("result_first_audio_ms", resultAudioAt - endAt)
                voice?.let { timing.put("speech_end_to_result_spoken_ms", resultAudioAt - it.lastVoiceAt) }
            }
            line("timing $timing", "timing $timing")
            runCatching { History.add(app, result) }
            each { it.onResult(result) }
        }
        if (settings.speak && !closed) {
            Speaker.say(app, spoken, settings) { report(it) }
            // If no audio starts (no speech engine), still report.
            main.postDelayed({ report(0) }, 8_000)
        } else {
            report(0)
        }
    }

    /** Where the time went, in milliseconds. Voice fields are present only for a spoken task. */
    private fun timing(outcome: JSONObject?, voice: VoiceTiming?, startAt: Long, endAt: Long, firstActionAt: Long): JSONObject {
        val t = JSONObject().put("source", if (voice != null) "voice" else "text")
        voice?.let {
            t.put("stt_engine", it.engine)
            t.put("speech_end_to_endpoint_ms", it.endpointAt - it.lastVoiceAt)
            t.put("endpoint_to_transcript_ms", it.transcriptAt - it.endpointAt)
            t.put("speech_end_to_transcript_ms", it.transcriptAt - it.lastVoiceAt)
            t.put("transcript_to_task_start_ms", startAt - it.transcriptAt)
        }
        outcome?.let { o ->
            t.put("model_calls_ms", o.optJSONArray("model_calls_ms") ?: JSONArray())
            val turns = o.optJSONArray("turns") ?: JSONArray()
            val runs = JSONArray()
            var actions = 0
            for (i in 0 until turns.length()) {
                val turn = turns.getJSONObject(i)
                runs.put(turn.optLong("run_ms"))
                actions += turn.optJSONArray("actions")?.length() ?: 0
            }
            t.put("segment_run_ms", runs).put("actions", actions)
            o.optJSONObject("timing")?.let { t.put("phases_ms", it) }
        }
        if (firstActionAt > 0) {
            t.put("task_start_to_first_action_ms", firstActionAt - startAt)
            voice?.let { t.put("speech_end_to_first_action_ms", firstActionAt - it.lastVoiceAt) }
        }
        t.put("task_ms", endAt - startAt)
        voice?.let { t.put("speech_end_to_task_done_ms", endAt - it.lastVoiceAt) }
        return t
    }

    /** A line of the run's log in the app. Logcat gets it in debug builds only; a release logs [event], if any. */
    private fun line(text: String, event: String? = null) {
        Diag.log(TAG, event, text)
        synchronized(log) {
            log.add(text)
            if (log.size > MAX_LINES) log.removeAt(0)
        }
        each { it.onLine(text) }
        if (running) AgentService.update(text)
    }

    private fun each(f: (Listener) -> Unit) = main.post { listeners.forEach(f) }

    /** The core's view of the app during a task: the device methods, plus the live log and the approval question. */
    private class TaskHost : Host {
        @Volatile var firstActionAt = 0L

        override fun call(method: String, argsJson: String): String = when (method) {
            "progress" -> {
                val text = JSONObject(argsJson).optString("line")
                line(text)
                follow(text)
                OK
            }
            "approve" -> {
                val args = JSONObject(argsJson)
                val what = args.optString("what")
                line("asking you: $what", "approval asked")
                val yes = ask(what, args.optBoolean("payment"))
                line(if (yes) "you allowed: $what" else "you did not allow: $what", if (yes) "approval given" else "approval refused")
                JSONObject().put("ok", true).put("result", JSONObject().put("approved", yes)).toString()
            }
            // Plan-check mode: the plan goes on the pill and waits for yes or no (assist/PlanCheck.kt).
            "plan" -> dev.parachute.android.assist.PlanCheck.host(argsJson)
            else -> {
                if (firstActionAt == 0L && method in ACTIONS) firstActionAt = SystemClock.uptimeMillis()
                // The pill names the step before the input goes out, so the words never trail the screen.
                if (method in ACTIONS) AndroidHost.shared.describe(method, argsJson)?.let { phrase(it.trim()) }?.let {
                    if (it != step) { step = it; publishWorking() }
                }
                AndroidHost.shared.call(method, argsJson)
            }
        }

        /**
         * Shows the question on the pill and waits for the tap. No overlay to show it on, no answer within
         * [APPROVAL_MS], or Stop all mean no: a risky step is never approved by default. A [payment] takes the tap;
         * no spoken yes allows it.
         */
        private fun ask(what: String, payment: Boolean): Boolean {
            if (com.phoneuse.service.PhoneUseAccessibilityService.instance == null || stopped) return false
            val p = Pending(synchronized(TaskRunner) { nextApproval++ })
            pending = p
            // The question names the thing, not only the button: what the control belongs to on the screen just read.
            val label = control(what)
            val about = label?.let { AndroidHost.shared.subject(it) }
            // What will be sent, and to whom, when the question is about a message. It is shown, never logged.
            val draft = if (what.endsWith("(may send a message)") || label?.substringBefore(' ')?.lowercase() in SENDS) AndroidHost.shared.draft() else null
            val reading = (30L * (draft?.text ?: what).length).coerceAtMost(40_000L)
            val clock = UiState.Countdown(SystemClock.uptimeMillis() + APPROVAL_MS + reading)
            UiBus.publish(
                UiState.Approval(
                    p.id, what, SystemClock.uptimeMillis() + APPROVAL_MS + reading, about?.name.orEmpty(), about?.detail.orEmpty(), about?.app.orEmpty(),
                    about?.bounds?.takeIf { !it.isEmpty }?.let { listOf(it.left, it.top, it.right, it.bottom) },
                    draft?.text.orEmpty(), draft?.to.orEmpty(), clock, payment,
                ),
            )
            // Said aloud too, short, and the microphone opens for the answer. What was typed is never read out.
            dev.parachute.android.assist.StepAsk.begin(p.id, dev.parachute.android.assist.StepAsk.Step(what, about?.name.orEmpty(), about?.app.orEmpty(), draft?.to.orEmpty(), payment)) { yes -> p.answer(yes == true, clear = yes != null) }
            // The countdown stands still while the user's finger reads a long question.
            var answered = false
            while (!answered && clock.left(SystemClock.uptimeMillis()) > 0) {
                answered = p.latch.await(clock.left(SystemClock.uptimeMillis()).coerceIn(1L, 200L), TimeUnit.MILLISECONDS)
            }
            p.answer(false, clear = false)
            dev.parachute.android.assist.StepAsk.end()
            if (p.allowed && !stopped) {
                // The tap is taken: the pill goes back to work, with its Stop. The step waits for words begun before it.
                publishWorking()
                if (dev.parachute.android.assist.AssistantService.live?.hearOut() == false) p.takeBack()
            }
            p.close()
            if (!p.allowed && !stopped) {
                refusedBySaying = answered && p.clear
                val why = if (answered && p.clear) "You said no" else "No answer"
                val done = label?.let { PAST[it.lowercase()] }
                refusal = when {
                    draft != null -> "$why, so the message was not sent."
                    done != null && !about?.name.isNullOrEmpty() -> "$why, so “${about?.name?.take(24)}” was not $done."
                    label != null -> "$why, so I didn’t tap “$label”."
                    else -> "$why, so I left it alone."
                }
            }

            pending = null
            publishWorking()
            // A Stop that came with the yes outranks it.
            return p.allowed && !stopped
        }

        /** The control's name in the core's question (`click "Delete"`), or null for any other question. */
        private fun control(what: String): String? =
            Regex("^click \"(.{1,24})\"$").find(what.trim())?.groupValues?.get(1)

        private companion object {
            const val OK = """{"ok":true,"result":{}}"""
        }
    }
}
