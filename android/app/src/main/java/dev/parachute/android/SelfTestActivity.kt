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
 * takes, without a model deciding), 8. the ways in (assistant role). The model is not part of this test; Settings
 * has "Test the model" for that.
 */
class SelfTestActivity : Activity() {
    private enum class Mark { WAITING, RUNNING, PASS, WARN, FAIL }

    private class Row(val icon: ImageView, val spinner: ProgressBar, val detail: TextView)
    private class Check(val title: String, val what: String, val run: () -> Pair<Mark, String>)

    private val main = Handler(Looper.getMainLooper())
    private lateinit var checks: List<Check>
    private val rows = ArrayList<Row>()
    private lateinit var summary: TextView
    private lateinit var start: TextView
    @Volatile private var running = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        checks = listOf(
            Check("Core", "The shared Rust core loads.", ::core),
            Check("Accessibility", "Parachute can see and tap.", ::accessibility),
            Check("Microphone", "Opens and gives sound.", ::microphone),
            Check("Speaking", "The phone says a short line.", ::speaking),
            Check("Hearing", "Say a few words when this step runs.", ::hearing),
            Check("Screen reading", "Reads the screen through the core.", ::reading),
            Check("Screen control", "Opens Settings, waits for it, goes Home.", ::program),
            Check("Ways in", "The assistant role and the tile.", ::waysIn),
        )
        val root = Kit.screen(this, "Self-test")
        summary = Kit.body(this, "Eight checks, about 30 seconds. No AI and no key are used (the model is skipped): this tests the phone, the permissions and Parachute's own engine.").apply { textSize = 16f }
        root.addView(summary, Kit.lp(start = dp(this, 8), end = dp(this, 8), bottom = dp(this, 16)))
        root.addView(Kit.card(this, padDp = 8) {
            for ((i, c) in checks.withIndex()) addView(row(i + 1, c))
        })
        start = Kit.filledButton(this, "Run the self-test", R.drawable.ic_play) { run() }
        root.addView(start, Kit.lp(top = dp(this, 20)))
        Kit.enter(root)
        if (intent?.getBooleanExtra("run", false) == true) root.post { run() }
    }

    private fun row(number: Int, c: Check): View {
        val icon = ImageView(this)
        val spinner = ProgressBar(this).apply { indeterminateTintList = ColorStateList.valueOf(Kit.col(context, R.color.primary)); visibility = View.GONE }
        val detail = Kit.body(this, c.what)
        rows.add(Row(icon, spinner, detail))
        return Kit.row(this) {
            minimumHeight = dp(context, 72)
            setPadding(dp(context, 16), dp(context, 12), dp(context, 16), dp(context, 12))
            addView(FrameLayout(context).apply {
                addView(icon, FrameLayout.LayoutParams(dp(context, 40), dp(context, 40)))
                addView(spinner, FrameLayout.LayoutParams(dp(context, 40), dp(context, 40)))
            }, LinearLayout.LayoutParams(dp(context, 40), dp(context, 40)))
            addView(Kit.column(context) {
                addView(Kit.text(context, c.title, 16f))
                addView(detail, Kit.lp(top = dp(context, 2)))
            }, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 16)))
        }.also { mark(number - 1, Mark.WAITING, null) }
    }

    private fun mark(i: Int, m: Mark, detail: String?) {
        val r = rows[i]
        val (drawable, fg) = when (m) {
            Mark.PASS -> R.drawable.ic_check to R.color.ok
            Mark.WARN -> R.drawable.ic_warn to R.color.warn
            Mark.FAIL -> R.drawable.ic_close to R.color.bad
            else -> R.drawable.ic_play to R.color.on_surface_variant
        }
        r.spinner.visibility = if (m == Mark.RUNNING) View.VISIBLE else View.GONE
        r.icon.visibility = if (m == Mark.RUNNING) View.INVISIBLE else View.VISIBLE
        r.icon.setImageResource(drawable)
        r.icon.imageTintList = ColorStateList.valueOf(Kit.col(this, fg))
        val p = dp(this, 9)
        r.icon.setPadding(p, p, p, p)
        r.icon.background = Kit.round(Kit.alpha(Kit.col(this, fg), 0.14f), dp(this, 20).toFloat())
        if (detail != null) {
            r.detail.text = detail
            r.detail.setTextColor(Kit.col(this, if (m == Mark.FAIL) R.color.bad else R.color.on_surface_variant))
        }
    }

    private fun run() {
        if (running) return
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED && AssistantService.testAudio == null) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            return
        }
        running = true
        Kit.enable(start, false)
        AssistantService.close(this) // The session would hold the microphone.
        for (i in checks.indices) mark(i, Mark.WAITING, checks[i].what)
        summary.text = "Running…"
        thread(name = "parachute-selftest") {
            val marks = ArrayList<Mark>()
            for ((i, c) in checks.withIndex()) {
                main.post { mark(i, Mark.RUNNING, null) }
                val (m, detail) = try { c.run() } catch (e: Throwable) { Mark.FAIL to "Failed: ${e.message ?: e.javaClass.simpleName}" }
                android.util.Log.i("ParachuteSelfTest", "${c.title}: $m: $detail")
                marks.add(m)
                main.post { mark(i, m, detail) }
            }
            main.post {
                running = false
                Kit.enable(start, true)
                start.text = "Run again"
                val failed = marks.count { it == Mark.FAIL }
                val warned = marks.count { it == Mark.WARN }
                summary.text = when {
                    failed > 0 -> "$failed of ${marks.size} checks failed. The lines below say what to fix."
                    warned > 0 -> "Everything essential works. $warned check${if (warned == 1) "" else "s"} could not be fully confirmed."
                    else -> "All ${marks.size} checks passed. Parachute is ready."
                }
                android.util.Log.i("ParachuteSelfTest", "result: ${marks.joinToString(",")}")
                // The last check went Home: come back to show the result.
                startActivity(intent.addFlags(android.content.Intent.FLAG_ACTIVITY_REORDER_TO_FRONT).putExtra("run", false))
            }
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) run()
        else { mark(2, Mark.FAIL, "The microphone is not allowed. Allow it in the app's permissions.") }
    }

    // ---- the checks (worker thread) ----------------------------------------------------------------------------

    private fun core(): Pair<Mark, String> = Mark.PASS to Core.nativeVersion()

    private fun accessibility(): Pair<Mark, String> =
        if (PhoneUseAccessibilityService.instance != null) Mark.PASS to "The accessibility service is on."
        else Mark.FAIL to "Turn on Parachute in Settings → Accessibility."

    /** One second of the microphone: it must open, and real microphones are never perfectly silent. */
    private fun microphone(): Pair<Mark, String> {
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) return Mark.FAIL to "The microphone is not allowed."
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
            frames == 0 -> Mark.FAIL to "The microphone gave no audio. Another app may be using it."
            peak == 0 -> Mark.WARN to "Opened, but the signal is pure silence (normal on an emulator without a microphone)."
            peak < 40 -> Mark.PASS to "Opened; the room is very quiet (peak $peak of 32768)."
            else -> Mark.PASS to "Opened and hears sound (peak ${peak * 100 / 32768}% of full scale)."
        }
    }

    /** The phone's own voice (never a cloud voice here): passes when audio starts. */
    private fun speaking(): Pair<Mark, String> {
        val started = CountDownLatch(1)
        val asked = SystemClock.uptimeMillis()
        var at = 0L
        Speaker.say(this, "Parachute self test.", AppSettings()) { at = it; started.countDown() }
        if (!started.await(8, TimeUnit.SECONDS)) return Mark.FAIL to "No speech engine answered. Install or enable a text-to-speech engine."
        Thread.sleep(1_800)
        return Mark.PASS to "Speech started after ${at - asked} ms."
    }

    /** The phone's own recognizer: passes when it returns words. */
    private fun hearing(): Pair<Mark, String> {
        val done = CountDownLatch(1)
        var result: Pair<Mark, String> = Mark.WARN to "Nothing was said in time. The recognizer started, but no words were heard."
        var voice: VoiceInput? = null
        val audio = AssistantService.testAudio
        AssistantService.testAudio = null
        main.post {
            voice = VoiceInput(this, { state, text ->
                when (state) {
                    VoiceInput.State.LISTENING -> main.post { mark(HEARING, Mark.RUNNING, if (text == "Listening…") "Listening: say a few words now…" else "Hearing: $text") }
                    VoiceInput.State.ERROR -> {
                        result = if (text.startsWith("Didn't")) Mark.WARN to "The recognizer works, but heard no words. Run again and speak."
                        else Mark.FAIL to text
                        done.countDown()
                    }
                    else -> Unit
                }
            }, { text, timing ->
                result = Mark.PASS to "Heard “$text” (${timing.engine})."
                done.countDown()
            }).also { it.start(AppSettings(), audio) }
        }
        done.await(14, TimeUnit.SECONDS)
        main.post { voice?.cancel() }
        return result
    }

    /** The core's "tree" request: the screen as the agent would see it. Passes when it has nodes. */
    private fun reading(): Pair<Mark, String> {
        if (PhoneUseAccessibilityService.instance == null) return Mark.FAIL to "Needs the accessibility service."
        val t0 = SystemClock.uptimeMillis()
        val reply = JSONObject(Core.nativeRun(AndroidHost.shared, JSONObject().put("op", "tree").put("limit", 300).toString()))
        if (!reply.optBoolean("ok")) return Mark.FAIL to "Could not read the screen: ${why(reply)}"
        val lines = reply.optString("view").lines().count { it.isNotBlank() }
        return if (lines > 1) Mark.PASS to "Read $lines lines of this screen in ${SystemClock.uptimeMillis() - t0} ms."
        else Mark.WARN to "The screen read came back empty."
    }

    /** Not required, so never a failure: says how Parachute can be opened from outside the app. */
    private fun waysIn(): Pair<Mark, String> =
        if (dev.parachute.android.assist.AssistService.held(this)) Mark.PASS to "Parachute is the phone's digital assistant: hold power or swipe from a corner."
        else Mark.WARN to "Another app is the digital assistant. Use the tile or the app, or choose Parachute in Settings."

    /** A fixed program through the core's "do" request: no model decides anything. */
    private fun program(): Pair<Mark, String> {
        if (PhoneUseAccessibilityService.instance == null) return Mark.FAIL to "Needs the accessibility service."
        val t0 = SystemClock.uptimeMillis()
        val open = doProgram(OPEN_SETTINGS)
        if (!open.optBoolean("ok")) return Mark.FAIL to "Could not open Settings: ${why(open)}"
        val t1 = SystemClock.uptimeMillis()
        val home = doProgram(GO_HOME)
        if (!home.optBoolean("ok")) return Mark.FAIL to "Settings opened, but going Home failed: ${why(home)}"
        return Mark.PASS to "Opened Settings in ${t1 - t0} ms and went Home in ${SystemClock.uptimeMillis() - t1} ms."
    }

    private fun doProgram(program: String): JSONObject =
        JSONObject(Core.nativeRun(AndroidHost.shared, JSONObject().put("op", "do").put("program", JSONObject(program)).toString()))

    private fun why(reply: JSONObject): String =
        (reply.optJSONObject("failure")?.toString() ?: reply.optString("error", "unknown")).take(160)

    private companion object {
        /** The row of the hearing check, which shows live what it hears. */
        const val HEARING = 4
        const val OPEN_SETTINGS = """{"version":1,"steps":[{"open":"com.android.settings"},
            {"wait_until":{"test":{"window":"com.android.settings"},"timeout_ms":8000,"stable_ms":300}}],
            "goal":{"window":"com.android.settings"}}"""
        const val GO_HOME = """{"version":1,"steps":[{"key":{"window":"com.android.settings","chord":"Home"}},
            {"wait_until":{"test":{"not":{"window":"com.android.settings"}},"timeout_ms":8000,"stable_ms":300}}],
            "goal":{"not":{"window":"com.android.settings"}}}"""
    }
}
