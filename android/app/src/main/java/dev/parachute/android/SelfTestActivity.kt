package dev.parachute.android

import android.Manifest
import android.app.Activity
import android.content.pm.PackageManager
import android.content.res.ColorStateList
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.View
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Kit
import dev.parachute.android.app.PillDemo
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.voice.Capture
import dev.parachute.android.voice.MicSource
import dev.parachute.android.voice.VoiceInput
import org.json.JSONObject
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread
import kotlin.math.abs

/**
 * The self-test. It needs no model and no key: it checks the parts Parachute stands on, one after the other, and
 * says in plain words what works and what does not.
 *
 * 1. the Rust core loads, 2. the accessibility service is on, 3. the microphone opens and gives sound,
 * 4. the phone speaks, 5. the phone hears words, 6. the core reads the screen (node count), 7. a fixed program
 * runs through the core's "do" request: open Settings, wait for its screen, go Home (the same path a real task
 * takes, without a model deciding), 8. the ways in (assistant role). The model is not part of this test: the row
 * under the list leads to the key's own test. Timings go to the log (tag ParachuteSelfTest), not to the screen.
 */
class SelfTestActivity : Activity() {
    private enum class Mark { WAITING, RUNNING, PASS, WARN, FAIL }

    private class Row(val line: View, val icon: ImageView, val spinner: ProgressBar, val detail: TextView, val button: TextView)
    private class Check(val title: String, val what: String, val run: () -> Pair<Mark, String>)

    private val main = Handler(Looper.getMainLooper())
    private lateinit var checks: List<Check>
    private val rows = ArrayList<Row>()
    private lateinit var summary: Kit.Status
    private lateinit var start: TextView
    private lateinit var progress: ProgressBar
    @Volatile private var running = false
    /** Stop was tapped: the check that runs is the last one. */
    @Volatile private var stopping = false

    /** The page was left for good: the checks still to come must not open Settings, press Home or bring it back. */
    @Volatile private var left = false
    private var hearing: VoiceInput? = null

    override fun onDestroy() {
        left = true
        hearing?.cancel()
        super.onDestroy()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        checks = listOf(
            Check("App engine", "Starts and answers", ::core),
            Check("Accessibility", "Is it on?", ::accessibility),
            Check("Microphone", "Listens for one second", ::microphone),
            Check("Speaking", "Says a short sentence", ::speaking),
            Check("Hearing", "Say a few words when it gets here", ::hearing),
            Check("Reading the screen", "Reads this page", ::reading),
            Check("Controlling the screen", "Opens Settings and comes back", ::program),
            Check("Ways to open it", "Power button and tile", ::waysIn),
        )
        val root = Kit.screen(this, "Self-test")
        root.addView(Kit.soft(this, "Eight checks of this phone, about 15 seconds. It uses no AI and no key."), Kit.lp(start = dp(this, 8), end = dp(this, 8), bottom = dp(this, 16)))
        // The button sits above the list, so it is in reach without scrolling.
        start = Kit.filledButton(this, "Run the self-test") { if (running) stop() else run() }
        root.addView(start)
        summary = Kit.Status(this)
        root.addView(summary.view, Kit.lp(top = dp(this, 12)))
        progress = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = checks.size
            progressTintList = ColorStateList.valueOf(Kit.col(context, R.color.primary))
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO // The line above it says the same.
            visibility = View.GONE
        }
        root.addView(progress, Kit.lp(Kit.MATCH, dp(this, 12), top = dp(this, 4), start = dp(this, 8), end = dp(this, 8)))
        root.addView(Kit.space(this, 16))
        root.addView(Kit.group(this) {
            for ((i, c) in checks.withIndex()) addView(row(i + 1, c))
        })
        root.addView(Kit.group(this) {
            addView(Kit.navRow(context, R.drawable.ic_l_play, "Play the pill demo", "See the pill at work, without AI") { PillDemo.play(this@SelfTestActivity) })
            addView(Kit.navRow(context, R.drawable.ic_l_key, "Test your AI key", "Asks your AI model one short question") { startActivity(android.content.Intent(context, SettingsActivity::class.java).putExtra("page", "model")) })
        }, Kit.lp(top = dp(this, 12)))
        Kit.enter(root)
        if (intent?.getBooleanExtra("run", false) == true) root.post { run() }
    }

    private fun row(number: Int, c: Check): View {
        val icon = ImageView(this)
        val spinner = ProgressBar(this).apply { indeterminateTintList = ColorStateList.valueOf(Kit.col(context, R.color.primary)); visibility = View.GONE }
        val mark = FrameLayout(this).apply {
            addView(icon, FrameLayout.LayoutParams(dp(context, 24), dp(context, 24)))
            addView(spinner, FrameLayout.LayoutParams(dp(context, 24), dp(context, 24)))
        }
        // The button comes only with a check that did not pass: see [fix].
        val button = Kit.smallButton(this, "", primary = false) { fix(number - 1) }.apply { visibility = View.GONE }
        val line = Kit.line(this, null, c.title, c.what, button) { fix(number - 1) }
        line.addView(mark, 0, Kit.lp(dp(this, 24), dp(this, 24), start = dp(this, 4), end = dp(this, 16)))
        rows.add(Row(line, icon, spinner, line.findViewWithTag("sub"), button))
        return line.also { mark(number - 1, Mark.WAITING, null) }
    }

    private fun mark(i: Int, m: Mark, detail: String?) {
        val r = rows[i]
        val (drawable, fg) = when (m) {
            Mark.PASS -> R.drawable.ic_l_ok to R.color.ok
            Mark.WARN -> R.drawable.ic_l_alert to R.color.warn
            Mark.FAIL -> R.drawable.ic_l_fail to R.color.bad
            else -> 0 to R.color.on_surface_variant
        }
        r.spinner.visibility = if (m == Mark.RUNNING) View.VISIBLE else View.GONE
        // Not run yet: an empty ring. While it runs the ring is the spinner's track.
        r.icon.setImageResource(drawable)
        r.icon.background = if (drawable == 0) Kit.round(0, dp(this, 12).toFloat(), dp(this, 2), Kit.alpha(Kit.col(this, R.color.on_surface_variant), 0.6f)) else null
        r.icon.imageTintList = ColorStateList.valueOf(Kit.col(this, fg))
        // Colour alone does not tell TalkBack how a check ended.
        r.line.stateDescription = when (m) { Mark.PASS -> "Passed"; Mark.WARN -> "Needs you"; Mark.FAIL -> "Failed"; Mark.RUNNING -> "Running"; Mark.WAITING -> "Not run yet" }
        val helps = m == Mark.FAIL || m == Mark.WARN
        r.line.isClickable = helps
        r.button.visibility = if (helps) View.VISIBLE else View.GONE
        r.button.text = if (fixFor(i) != null) "Fix" else "Try again"
        if (detail != null) {
            r.detail.text = detail
            r.detail.setTextColor(if (m == Mark.FAIL) Kit.col(this, R.color.bad) else Kit.alpha(Kit.col(this, R.color.on_surface), 0.86f))
        }
    }

    /** Where a check that did not pass is put right, or null when a tap cannot help. */
    private fun fixFor(i: Int): (() -> Unit)? = when (i) {
        ACCESSIBILITY, READING, CONTROL -> if (PhoneUseAccessibilityService.instance != null) null else ({ PermissionActivity.show(this, PermissionActivity.ACCESSIBILITY) })
        MICROPHONE -> if (PermissionActivity.granted(this, PermissionActivity.MICROPHONE)) null else ({ PermissionActivity.show(this, PermissionActivity.MICROPHONE) })
        WAYS_IN -> ({ startActivity(android.content.Intent(this, SettingsActivity::class.java).putExtra("page", "calling")) })
        else -> null
    }

    /** A tap on a check that did not pass: to where it is put right, else that one check again. */
    private fun fix(i: Int) { if (!running) fixFor(i)?.invoke() ?: run(listOf(i)) }

    private fun stop() {
        stopping = true
        start.text = "Stopping…"
        Kit.enable(start, false)
    }

    /** How each check ended, by its place; written by the worker, read when it is done. */
    private val results = java.util.concurrent.ConcurrentHashMap<Int, Mark>()

    /** Runs the checks at [which] places, all of them unless one is tried again. */
    private fun run(which: List<Int> = checks.indices.toList()) {
        if (running) return
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED && AssistantService.testAudio == null) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            return
        }
        running = true
        stopping = false
        AssistantService.close() // The session would hold the microphone.
        for (i in which) { mark(i, Mark.WAITING, checks[i].what); results.remove(i) }
        start.text = "Stop"
        progress.progress = 0
        progress.max = which.size
        progress.visibility = View.VISIBLE
        thread(name = "parachute-selftest") {
            for ((n, i) in which.withIndex()) {
                if (stopping || left) break
                val c = checks[i]
                main.post { mark(i, Mark.RUNNING, null); progress.setProgress(n, true); summary.working((if (which.size > 1) "Check ${n + 1} of ${which.size} · " else "") + c.title) }
                val (m, detail) = try { c.run() } catch (e: Throwable) { Diag.log("ParachuteSelfTest", "${c.title} threw ${e.javaClass.simpleName}", "${c.title} threw ${e.stackTraceToString()}"); Mark.FAIL to "This check broke off." }
                Diag.log("ParachuteSelfTest", "${c.title}: $m", "${c.title}: $m: $detail") // $detail may hold what was heard.
                results[i] = m
                main.post { mark(i, m, detail) }
            }
            main.post { finished() }
        }
    }

    private fun finished() {
        if (left) return
        running = false
        Kit.enable(start, true)
        start.text = "Run again"
        progress.visibility = View.GONE
        val failed = results.values.count { it == Mark.FAIL }
        val warned = results.values.count { it == Mark.WARN }
        when {
            results.size < checks.size -> summary.working("Stopped after ${results.size} of ${checks.size} checks")
            failed > 0 -> summary.bad((if (failed == 1) "1 check failed" else "$failed checks failed") + ". See the red ${if (failed == 1) "line" else "lines"} below.")
            warned > 0 -> summary.warn((if (warned == 1) "1 check needs" else "$warned checks need") + " you. The other ${results.size - warned} passed.")
            else -> summary.ok("Everything works")
        }
        Diag.log("ParachuteSelfTest", "result: ${checks.indices.joinToString(",") { "${results[it]}" }}")
        // The control check went Home: come back to show the result.
        startActivity(intent.addFlags(android.content.Intent.FLAG_ACTIVITY_REORDER_TO_FRONT).putExtra("run", false))
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) run()
        else if (grantResults.isNotEmpty()) { mark(MICROPHONE, Mark.FAIL, "Not allowed"); PermissionActivity.show(this, PermissionActivity.MICROPHONE) }
    }

    // ---- the checks (worker thread) ----------------------------------------------------------------------------

    private fun core(): Pair<Mark, String> = Mark.PASS to "Works · version ${Core.nativeVersion().substringAfterLast(' ')}"

    private fun accessibility(): Pair<Mark, String> =
        if (PhoneUseAccessibilityService.instance != null) Mark.PASS to "On"
        else Mark.FAIL to "Off"

    /** One second of the microphone: it must open, and real microphones are never perfectly silent. */
    private fun microphone(): Pair<Mark, String> {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return Mark.FAIL to "Not allowed"
        var peak = 0
        var frames = 0
        MicSource().use { mic ->
            val frame = ShortArray(Capture.FRAME_SAMPLES)
            val end = SystemClock.uptimeMillis() + 1_000
            while (SystemClock.uptimeMillis() < end) {
                val n = mic.read(frame)
                if (n <= 0) break
                frames++
                for (i in 0 until n) peak = maxOf(peak, abs(frame[i].toInt()))
            }
        }
        return when {
            frames == 0 -> Mark.FAIL to "No sound came in. Close other apps that use the microphone."
            peak == 0 -> Mark.WARN to "It is on, but hears only silence. Is it muted or covered?"
            peak < 40 -> Mark.PASS to "Works · the room is very quiet"
            else -> Mark.PASS to "Works · it hears the room"
        }
    }

    /** The phone's own voice (never a cloud voice here): passes when audio starts. */
    private fun speaking(): Pair<Mark, String> {
        val started = CountDownLatch(1)
        val asked = SystemClock.uptimeMillis()
        var at = 0L
        Speaker.say(this, "Parachute self-test.", AppSettings()) { at = it; started.countDown() }
        if (!started.await(8, TimeUnit.SECONDS)) return Mark.FAIL to "This phone has no voice. Install “Speech Services by Google”."
        Thread.sleep(1_800)
        return Mark.PASS to "Played “Parachute self-test”"
            .also { Diag.log("ParachuteSelfTest", "speech started after ${at - asked} ms") }
    }

    /** The phone's own recognizer: passes when it returns words. */
    private fun hearing(): Pair<Mark, String> {
        val done = CountDownLatch(1)
        var result: Pair<Mark, String> = Mark.WARN to "Heard no words. Say something this time."
        val audio = AssistantService.testAudio
        AssistantService.testAudio = null
        main.post {
            if (left) { done.countDown(); return@post }
            hearing = VoiceInput(this, { state, text ->
                when (state) {
                    VoiceInput.State.LISTENING -> main.post { mark(HEARING, Mark.RUNNING, if (text == "Listening…") "Say something now, for example “hello”" else "“$text”") }
                    VoiceInput.State.ERROR -> {
                        result = if (text.startsWith("Didn't")) Mark.WARN to "Heard no words. Say something this time."
                        else Mark.FAIL to text
                        done.countDown()
                    }
                    else -> Unit
                }
            }, { text, timing ->
                result = Mark.PASS to "Heard “$text”"
                done.countDown()
            }).also { it.start(AppSettings(), audio) }
        }
        done.await(14, TimeUnit.SECONDS)
        main.post { hearing?.cancel() }
        return result
    }

    /** The core's "tree" request: the screen as the agent would see it. Passes when it has nodes. */
    private fun reading(): Pair<Mark, String> {
        if (PhoneUseAccessibilityService.instance == null) return Mark.FAIL to "Needs accessibility"
        val t0 = SystemClock.uptimeMillis()
        val reply = JSONObject(Core.nativeRun(AndroidHost.shared, JSONObject().put("op", "tree").put("limit", 300).toString()))
        if (!reply.optBoolean("ok")) return Mark.FAIL to "Could not read this page.".also { why(reply) }
        val lines = reply.optString("view").lines().count { it.isNotBlank() }
        return if (lines > 1) Mark.PASS to "Works".also { Diag.log("ParachuteSelfTest", "$lines lines in ${SystemClock.uptimeMillis() - t0} ms") }
        else Mark.WARN to "The page came back empty."
    }

    /** Not required, so never a failure: says how Parachute can be opened from outside the app. */
    private fun waysIn(): Pair<Mark, String> =
        if (dev.parachute.android.assist.AssistService.held(this)) Mark.PASS to (if (getSharedPreferences("app", MODE_PRIVATE).getBoolean("tile_added", false)) "Power button and tile are set up" else "The power button is set up")
        else Mark.WARN to "The power button opens another app"

    /** A fixed program through the core's "do" request: no model decides anything. */
    private fun program(): Pair<Mark, String> {
        if (PhoneUseAccessibilityService.instance == null) return Mark.FAIL to "Needs accessibility"
        val t0 = SystemClock.uptimeMillis()
        val open = PillDemo.doProgram(PillDemo.OPEN_SETTINGS)
        if (!open.optBoolean("ok")) return Mark.FAIL to "Settings did not open in time.".also { why(open) }
        if (left) return Mark.WARN to "Closed before it was done."
        val t1 = SystemClock.uptimeMillis()
        val home = PillDemo.doProgram(PillDemo.GO_HOME)
        if (!home.optBoolean("ok")) return Mark.FAIL to "Settings opened, but did not close in time.".also { why(home) }
        return Mark.PASS to "Works".also { Diag.log("ParachuteSelfTest", "opened Settings in ${t1 - t0} ms, went Home in ${SystemClock.uptimeMillis() - t1} ms") }
    }

    /** The engine's own reason, for the log only: it is JSON, not a sentence. */
    private fun why(reply: JSONObject) {
        val failure = reply.optJSONObject("failure")
        // The failure tells what was on the screen; only its reason (a code) goes into a release's log.
        Diag.log("ParachuteSelfTest", "failed: ${failure?.optString("reason") ?: "error"}", (failure?.toString() ?: reply.optString("error", "unknown")).take(400))
    }

    private companion object {
        // The rows that something is done with, by their place in the list.
        const val ACCESSIBILITY = 1
        const val MICROPHONE = 2
        /** Shows live what it hears. */
        const val HEARING = 4
        const val READING = 5
        const val CONTROL = 6
        const val WAYS_IN = 7
    }
}
