package dev.parachute.android

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.voice.VoiceInput
import org.json.JSONObject
import java.io.File

/**
 * The one screen: what is still to set up, the task box with the mic and Run, Stop, and the live log.
 * A spoken task starts as soon as its text is ready; a typed one on Run.
 */
class MainActivity : Activity(), TaskRunner.Listener {
    private lateinit var setup: LinearLayout
    private lateinit var task: EditText
    private lateinit var mic: Button
    private lateinit var run: Button
    private lateinit var stop: Button
    private lateinit var heard: TextView
    private lateinit var log: TextView
    private lateinit var scroll: ScrollView
    private lateinit var voice: VoiceInput

    /** A WAV file to use in place of the microphone for the next listen. Set only by the debug build's receiver. */
    private var testAudio: File? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pad = dp(16)
        setup = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        task = EditText(this).apply {
            hint = "What should I do?"
            minLines = 2
            imeOptions = EditorInfo.IME_ACTION_GO
            setOnEditorActionListener { _, action, _ -> if (action == EditorInfo.IME_ACTION_GO) { runTyped(); true } else false }
        }
        mic = Button(this).apply { text = "🎤  Speak"; isAllCaps = false; setOnClickListener { toggleMic() } }
        run = Button(this).apply { text = "Run"; isAllCaps = false; setOnClickListener { runTyped() } }
        stop = Button(this).apply { text = "■  Stop"; isAllCaps = false; isEnabled = false; setOnClickListener { TaskRunner.stop() } }
        heard = TextView(this).apply { textSize = 15f; setPadding(0, dp(6), 0, dp(6)) }
        log = TextView(this).apply { textSize = 12f; typeface = Typeface.MONOSPACE; setTextIsSelectable(true) }
        scroll = ScrollView(this).apply { addView(log) }
        val buttons = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            for (b in listOf(mic, run, stop)) addView(b, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        }
        val header = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            addView(TextView(this@MainActivity).apply { text = "Parachute"; textSize = 22f; typeface = Typeface.DEFAULT_BOLD },
                LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            addView(Button(this@MainActivity).apply {
                text = "Settings"; isAllCaps = false
                setOnClickListener { startActivity(Intent(this@MainActivity, SettingsActivity::class.java)) }
            })
        }
        actionBar?.hide()
        val content = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            addView(header); addView(setup); addView(task); addView(buttons); addView(heard)
            addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))
        }
        // Android 15+ draws apps edge to edge; the outer frame keeps the content out from under the bars
        // (it replaces its own padding with the insets, so the margin lives on the inner layout).
        setContentView(android.widget.FrameLayout(this).apply { fitsSystemWindows = true; addView(content) })
        voice = VoiceInput(this, ::onVoiceState) { text, timing ->
            task.setText(text)
            startTask(text, timing)
        }
        Speaker.warm(this)
        log.text = TaskRunner.lines().joinToString("\n")
        if (Build.VERSION.SDK_INT >= 33 && !granted(Manifest.permission.POST_NOTIFICATIONS) && savedInstanceState == null) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_NOTIFY)
        }
        current = this
    }

    override fun onStart() {
        super.onStart()
        TaskRunner.addListener(this)
        onRunning(TaskRunner.running)
        log.text = TaskRunner.lines().joinToString("\n")
    }

    override fun onResume() {
        super.onResume()
        showSetup()
        // The system binds the accessibility service a moment after the app starts; look again.
        setup.postDelayed({ if (!isDestroyed) showSetup() }, 1500)
    }

    override fun onStop() {
        TaskRunner.removeListener(this)
        voice.cancel()
        super.onStop()
    }

    override fun onDestroy() {
        if (current === this) current = null
        super.onDestroy()
    }

    /** The steps still open, each with the button that does it. Empty when everything is ready. */
    private fun showSetup() {
        setup.removeAllViews()
        fun step(label: String, action: () -> Unit) = setup.addView(Button(this).apply {
            text = label; isAllCaps = false; setOnClickListener { action() }
        })
        if (PhoneUseAccessibilityService.instance == null) {
            step("1. Turn on Parachute in Accessibility settings") { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
        }
        if (!SettingsStore(this).load().ready) {
            step("2. Enter the model's API key and name") { startActivity(Intent(this, SettingsActivity::class.java)) }
        }
        if (!granted(Manifest.permission.RECORD_AUDIO)) {
            step("3. Allow the microphone, to talk to Parachute") { requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQ_MIC_ONLY) }
        }
    }

    private fun granted(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    private fun toggleMic() {
        if (voice.listening) {
            voice.stop()
            return
        }
        if (TaskRunner.running) return
        // A test file needs no microphone.
        if (testAudio == null && !granted(Manifest.permission.RECORD_AUDIO)) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQ_MIC)
            return
        }
        Speaker.stop()
        TaskRunner.prewarm(this)
        voice.start(SettingsStore(this).load(), testAudio)
        testAudio = null
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        showSetup()
        if (requestCode == REQ_MIC && grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) toggleMic()
    }

    private fun onVoiceState(state: VoiceInput.State, text: String) {
        mic.text = if (state == VoiceInput.State.LISTENING) "■  Done talking" else "🎤  Speak"
        heard.text = when (state) {
            VoiceInput.State.LISTENING, VoiceInput.State.TRANSCRIBING -> "🎤 $text"
            VoiceInput.State.ERROR -> text
            VoiceInput.State.IDLE -> ""
        }
    }

    private fun runTyped() = startTask(task.text.toString().trim(), null)

    private fun startTask(text: String, timing: VoiceTiming?) {
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(task.windowToken, 0)
        log.text = ""
        if (TaskRunner.start(this, text, timing)) {
            // Hand the screen back to the app the task is about; progress stays in the notification and the chip.
            moveTaskToBack(true)
        }
    }

    override fun onLine(line: String) {
        log.append(if (log.text.isEmpty()) line else "\n$line")
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }

    override fun onRunning(running: Boolean) {
        stop.isEnabled = running
        run.isEnabled = !running
        mic.isEnabled = !running
    }

    override fun onResult(result: JSONObject) {
        heard.text = (if (result.optBoolean("ok")) "✓ " else "✗ ") + result.optString("summary")
    }

    /** Test hook: listen now, with [wav] in place of the microphone (null = the real microphone). */
    fun listenForTest(wav: File?) {
        testAudio = wav
        if (!voice.listening) toggleMic()
    }

    /** Test hook: type [text] and press Run. */
    fun runForTest(text: String) {
        task.setText(text)
        runTyped()
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    companion object {
        private const val REQ_MIC = 1
        private const val REQ_MIC_ONLY = 2
        private const val REQ_NOTIFY = 3

        /** The activity on screen, for the debug build's receiver. */
        @Volatile
        var current: MainActivity? = null
            private set
    }
}
