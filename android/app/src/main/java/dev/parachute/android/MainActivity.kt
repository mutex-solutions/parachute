package dev.parachute.android

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.os.Build
import android.os.Bundle
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Aurora
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.assist.AssistService
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject

/**
 * Home. The hero opens the assistant (the pill then stays on top of every app until it is closed) and mirrors what
 * the assistant is doing; under it, a box for a typed task, what is still to set up, the way to the self-test, the
 * settings and the help, and the last run with its log.
 */
class MainActivity : Activity(), TaskRunner.Listener {
    private lateinit var aurora: Aurora
    private lateinit var heroButton: ImageView
    private lateinit var heroTitle: TextView
    private lateinit var heroSub: TextView
    private lateinit var task: EditText
    private lateinit var setup: LinearLayout
    private lateinit var lastRun: LinearLayout
    private lateinit var lastSummary: TextView
    private lateinit var log: TextView

    private val states = UiBus.StateListener { showState(it) }
    private val sessionChanged = { runOnUiThread { showState(UiBus.current) } }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val store = SettingsStore(this)
        Kit.applyTheme(this, store.load().theme)
        if (!store.welcomed && savedInstanceState == null) startActivity(Intent(this, OnboardingActivity::class.java))

        val root = Kit.screen(this, null, back = false) {
            addView(Kit.iconButton(this@MainActivity, R.drawable.ic_help, "Help", R.color.on_surface_variant) { open(HelpActivity::class.java) })
            addView(Kit.iconButton(this@MainActivity, R.drawable.ic_settings, "Settings", R.color.on_surface_variant) { open(SettingsActivity::class.java) })
        }
        root.addView(hero(), Kit.lp(Kit.MATCH, dp(this, 348)))
        root.addView(taskBox(), Kit.lp(top = dp(this, 12)))
        setup = Kit.column(this)
        root.addView(setup)
        root.addView(Kit.card(this, padDp = 8) {
            addView(Kit.navRow(context, R.drawable.ic_check_circle, "Self-test", "Check the microphone, voice and screen control. No AI needed.") { open(SelfTestActivity::class.java) })
            addView(Kit.navRow(context, R.drawable.ic_settings, "Settings", "Model, checker, voice, turn detection, look") { open(SettingsActivity::class.java) })
            addView(Kit.navRow(context, R.drawable.ic_help, "Help", "What to say, how to open and stop Parachute") { open(HelpActivity::class.java) })
        }, Kit.lp(top = dp(this, 12)))
        lastSummary = Kit.text(this, "", 15f)
        log = Kit.text(this, "", 12f, R.color.on_surface_variant).apply { typeface = Typeface.MONOSPACE; setTextIsSelectable(true); visibility = View.GONE }
        lastRun = Kit.card(this) {
            addView(Kit.label(context, "LAST RUN"))
            addView(lastSummary, Kit.lp(top = dp(context, 8)))
            addView(Kit.textButton(context, "Show the log") { log.visibility = if (log.visibility == View.GONE) View.VISIBLE else View.GONE }.apply { setPadding(0, 0, 0, 0); minHeight = dp(context, 40) }, Kit.lp(Kit.WRAP, Kit.WRAP))
            addView(log)
            visibility = View.GONE
        }
        root.addView(lastRun, Kit.lp(top = dp(this, 12)))
        Kit.enter(root)
        Speaker.warm(this)
        if (Build.VERSION.SDK_INT >= 33 && !granted(Manifest.permission.POST_NOTIFICATIONS) && savedInstanceState == null && store.welcomed) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_NOTIFY)
        }
        current = this
    }

    private fun open(what: Class<out Activity>) = startActivity(Intent(this, what))

    /** The smoky card with the big talk button. */
    private fun hero(): View {
        aurora = Aurora(this)
        heroButton = ImageView(this).apply {
            setImageResource(R.drawable.ic_mic)
            imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(context, R.color.bg))
            val p = dp(context, 30)
            setPadding(p, p, p, p)
            background = Kit.pressable(context, Kit.col(context, R.color.on_surface), 48, Kit.col(context, R.color.bg))
            elevation = dp(context, 6).toFloat()
            contentDescription = "Talk to Parachute"
            setOnClickListener { toggleAssistant() }
        }
        heroTitle = Kit.text(this, "", 22f, medium = true).apply { gravity = Gravity.CENTER; maxLines = 2; ellipsize = TextUtils.TruncateAt.END }
        heroSub = Kit.body(this, "").apply { gravity = Gravity.CENTER; maxLines = 3; ellipsize = TextUtils.TruncateAt.END }
        val mark = Kit.row(this) {
            addView(Kit.icon(context, R.drawable.ic_parachute, R.color.on_surface, 22))
            addView(Kit.text(context, "Parachute", 18f, medium = true), Kit.lp(Kit.WRAP, Kit.WRAP, start = dp(context, 8)))
        }
        return FrameLayout(this).apply {
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 36).toFloat())
            clipToOutline = true
            addView(aurora, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
            // A veil keeps the text readable over the brightest smoke.
            addView(View(context).apply { setBackgroundColor(Kit.alpha(Kit.col(context, R.color.surface), 0.42f)) }, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
            addView(mark, FrameLayout.LayoutParams(Kit.WRAP, Kit.WRAP, Gravity.TOP or Gravity.START).apply { setMargins(dp(context, 24), dp(context, 22), 0, 0) })
            addView(Kit.column(context) {
                gravity = Gravity.CENTER_HORIZONTAL
                addView(heroButton, LinearLayout.LayoutParams(dp(context, 96), dp(context, 96)))
                addView(heroTitle, Kit.lp(top = dp(context, 22)))
                addView(heroSub, Kit.lp(top = dp(context, 6)))
            }, FrameLayout.LayoutParams(Kit.MATCH, Kit.WRAP, Gravity.CENTER).apply { setMargins(dp(context, 28), dp(context, 34), dp(context, 28), 0) })
        }
    }

    /** "Or type it": a pill-shaped box with a send button. */
    private fun taskBox(): View {
        task = EditText(this).apply {
            hint = "Or type what you want done"
            textSize = 16f
            background = null
            maxLines = 4
            setTextColor(Kit.col(context, R.color.on_surface))
            setHintTextColor(Kit.alpha(Kit.col(context, R.color.on_surface_variant), 0.7f))
            imeOptions = EditorInfo.IME_ACTION_GO
            setRawInputType(android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_FLAG_CAP_SENTENCES)
            setOnEditorActionListener { _, action, _ -> if (action == EditorInfo.IME_ACTION_GO) { runTyped(); true } else false }
        }
        val send = ImageView(this).apply {
            setImageResource(R.drawable.ic_send)
            imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(context, R.color.on_primary))
            val p = dp(context, 10)
            setPadding(p, p, p, p)
            background = Kit.pressable(context, Kit.col(context, R.color.primary), 22, Kit.col(context, R.color.on_primary))
            contentDescription = "Run"
            setOnClickListener { runTyped() }
        }
        return Kit.row(this) {
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 32).toFloat())
            setPadding(dp(context, 20), dp(context, 6), dp(context, 8), dp(context, 6))
            minimumHeight = dp(context, 60)
            addView(task, Kit.lp(0, Kit.WRAP, 1f))
            addView(send, LinearLayout.LayoutParams(dp(context, 44), dp(context, 44)))
        }
    }

    override fun onStart() {
        super.onStart()
        TaskRunner.addListener(this)
        UiBus.addStateListener(states)
        AssistantService.onChanged.add(sessionChanged)
        showLast()
    }

    override fun onResume() {
        super.onResume()
        showSetup()
        // The system binds the accessibility service a moment after the app starts; look again.
        setup.postDelayed({ if (!isDestroyed) showSetup() }, 1500)
    }

    override fun onStop() {
        TaskRunner.removeListener(this)
        UiBus.removeStateListener(states)
        AssistantService.onChanged.remove(sessionChanged)
        super.onStop()
    }

    override fun onDestroy() {
        if (current === this) current = null
        super.onDestroy()
    }

    /** The hero mirrors the assistant: what the pill says over other apps, it says here. */
    private fun showState(state: UiState) {
        val open = AssistantService.isOpen
        var title = if (open) "Ready" else "Talk to Parachute"
        var sub = if (open) "The pill stays on top of your apps. Tap to talk, or just speak."
        else "Tap, long-press the power button, or use the tile. It stays on top until you close it."
        var icon = R.drawable.ic_mic
        var level = 0f
        var speed = 0.25f
        var intensity = if (open) 0.85f else 0.7f
        when (state) {
            is UiState.Listening -> { title = state.partial.ifBlank { "Listening…" }; sub = "Tap when you are done, or just stop talking."; level = state.level; intensity = 1f; speed = 0.5f }
            is UiState.Heard -> { title = "“${state.text}”"; sub = "On it."; speed = 0.9f; intensity = 1f }
            is UiState.Plan -> { title = "Here's the plan"; sub = state.summary }
            is UiState.Working -> { title = state.title.ifBlank { "Working…" }; sub = state.step; icon = R.drawable.ic_stop; speed = 1.1f; intensity = 1f }
            is UiState.Approval -> { title = "Waiting for you"; sub = state.action; icon = R.drawable.ic_stop }
            is UiState.Done -> { title = if (state.ok) "Done" else "Not done"; sub = state.result }
            is UiState.Error -> { title = "Something is missing"; sub = state.message }
            else -> Unit
        }
        if (TaskRunner.running) { icon = R.drawable.ic_stop; speed = 1.1f; if (state !is UiState.Working && state !is UiState.Approval) { title = "Working…"; sub = TaskRunner.lines().lastOrNull().orEmpty() } }
        heroTitle.text = title
        heroSub.text = sub
        heroButton.setImageResource(icon)
        heroButton.contentDescription = if (icon == R.drawable.ic_stop) "Stop" else "Talk to Parachute"
        aurora.level = level
        aurora.speed = speed
        aurora.intensity = intensity
    }

    /** Open steps of the setup, as one card that leads to the welcome flow. Gone when all is ready. */
    private fun showSetup() {
        setup.removeAllViews()
        val missing = ArrayList<String>()
        if (PhoneUseAccessibilityService.instance == null) missing.add("turn on the accessibility service")
        if (!SettingsStore(this).load().ready) missing.add("set up the model")
        if (!granted(Manifest.permission.RECORD_AUDIO)) missing.add("allow the microphone")
        if (missing.isNotEmpty()) {
            setup.addView(Kit.card(this, colorId = R.color.primary_container) {
                addView(Kit.text(context, "Finish setting up", 18f, R.color.on_primary_container, medium = true))
                addView(Kit.text(context, "Still to do: ${missing.joinToString(", ")}.", 14f, R.color.on_primary_container), Kit.lp(top = dp(context, 4)))
                addView(Kit.filledButton(context, "Continue setup") { open(OnboardingActivity::class.java) }, Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(context, 14)))
            }, Kit.lp(top = dp(this, 12)))
        } else if (!AssistService.held(this)) {
            setup.addView(Kit.card(this, padDp = 8) {
                addView(Kit.navRow(context, R.drawable.ic_assistant, "Make Parachute your assistant", "Then a long press on the power button opens it anywhere.") { startActivity(AssistService.settingsIntent()) })
            }, Kit.lp(top = dp(this, 12)))
        }
        showState(UiBus.current)
    }

    private fun granted(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** The hero button: stops a running task, else opens the assistant or, when it listens, ends the turn. */
    private fun toggleAssistant() {
        when {
            TaskRunner.running -> TaskRunner.stop()
            AssistantService.testAudio == null && !granted(Manifest.permission.RECORD_AUDIO) -> requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQ_MIC)
            AssistantService.isOpen -> UiBus.act(dev.parachute.android.ui.UiAction.TapToTalk)
            else -> AssistantService.open(this, "app")
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        showSetup()
        if (requestCode == REQ_MIC && grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) toggleAssistant()
    }

    private fun runTyped() {
        val text = task.text.toString().trim()
        if (text.isEmpty()) return
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(task.windowToken, 0)
        task.setText("")
        // Through the session, so the pill, the result and the follow-up listening are the same as for a spoken task.
        AssistantService.task(this, text)
    }

    private fun showLast() {
        val lines = TaskRunner.lines()
        log.text = lines.joinToString("\n")
        val end = lines.lastOrNull { it.startsWith("DONE") || it.startsWith("NOT DONE") || it.startsWith("STOPPED") }
        lastRun.visibility = if (lines.isEmpty()) View.GONE else View.VISIBLE
        lastSummary.text = end ?: lines.firstOrNull().orEmpty()
    }

    override fun onLine(line: String) = showLast()

    override fun onRunning(running: Boolean) {
        showState(UiBus.current)
        // Hand the screen back to the app the task is about; progress stays on the pill and in the notification.
        if (running) moveTaskToBack(true)
    }

    override fun onResult(result: JSONObject) = showLast()

    /** Test hook: type [text] and press Run. */
    fun runForTest(text: String) {
        task.setText(text)
        runTyped()
    }

    companion object {
        private const val REQ_MIC = 1
        private const val REQ_NOTIFY = 3

        /** The activity on screen, for the debug build's receiver. */
        @Volatile
        var current: MainActivity? = null
            private set
    }
}
