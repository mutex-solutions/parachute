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
import dev.parachute.android.app.Problems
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
    private lateinit var statusLine: TextView
    private lateinit var statusIcon: ImageView
    private lateinit var heroOrb: View
    /** What stands in the top bar. The pill lands exactly there, so the bar is cleared while the pill is shown. */
    private val barViews = ArrayList<View>()
    private var allSet = false
    private var pillWasShown = false
    /** A failure that stands in the way of every task, from the last run ([Problems.last]). */
    private var standing: dev.parachute.android.app.Problem? = null
    private lateinit var recent: LinearLayout
    private lateinit var task: EditText
    private lateinit var setup: LinearLayout
    private lateinit var lastRun: LinearLayout
    private lateinit var lastSummary: TextView
    private lateinit var log: TextView

    private val states = UiBus.StateListener { showState(it) }
    private val sessionChanged = { runOnUiThread { showState(UiBus.current) } }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // The keyboard comes only when the text box is tapped, not each time the app returns.
        window.setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN or android.view.WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE)
        val store = SettingsStore(this)
        Kit.applyTheme(this, store.load().theme)
        if (!store.welcomed && savedInstanceState == null) startActivity(Intent(this, OnboardingActivity::class.java))

        // The bar: the wordmark on the left (its middle is where the pill lands), Help on the right.
        // (The column takes the focus first, so the text box does not open the keyboard by itself.)
        val root = Kit.screen(this, null, back = false, leading = {
            addView(Kit.icon(context, R.drawable.ic_parachute, R.color.on_surface, 24).also { barViews.add(it) }, Kit.lp(dp(context, 24), dp(context, 24), start = dp(context, 20)))
            addView(Kit.text(context, "Parachute", 20f).also { barViews.add(it) }, Kit.lp(Kit.WRAP, Kit.WRAP, start = dp(context, 12)))
        }, actions = {
            addView(Kit.iconButton(context, R.drawable.ic_l_info, "Help") { open(HelpActivity::class.java) }.also { barViews.add(it) })
        })
        statusIcon = Kit.icon(this, R.drawable.ic_l_ok, R.color.ok, 20)
        statusLine = Kit.text(this, "", 14f, R.color.ok)
        root.addView(Kit.row(this) {
            minimumHeight = dp(context, 48)
            addView(statusIcon, Kit.lp(dp(context, 20), dp(context, 20), start = dp(context, 12), end = dp(context, 10)))
            addView(statusLine, Kit.lp(0, Kit.WRAP, 1f, end = dp(context, 12)))
            setOnClickListener {
                if (!allSet) open(OnboardingActivity::class.java)
                else if (standing?.where == dev.parachute.android.app.Problem.Where.MODEL) startActivity(Intent(context, SettingsActivity::class.java).putExtra("page", "model"))
            }
        })
        root.addView(hero(), Kit.lp(top = dp(this, 12)))
        root.addView(taskBox(), Kit.lp(top = dp(this, 20)))
        setup = Kit.column(this)
        root.addView(setup)
        recent = Kit.column(this)
        root.addView(recent)
        root.addView(Kit.group(this) {
            addView(Kit.navRow(context, R.drawable.ic_l_model, "Settings", "AI key, voice, safety, look") { open(SettingsActivity::class.java) })
            addView(Kit.navRow(context, R.drawable.ic_l_pulse, "Self-test", "Checks everything without AI") { open(SelfTestActivity::class.java) })
        }, Kit.lp(top = dp(this, 16)))
        lastSummary = Kit.text(this, "", 14f)
        log = Kit.text(this, "", 12f, R.color.on_surface_variant).apply { typeface = Typeface.MONOSPACE; setTextIsSelectable(true); visibility = View.GONE }
        lastRun = Kit.card(this) {
            addView(Kit.label(context, "Last run"))
            addView(lastSummary, Kit.lp(top = dp(context, 8)))
            addView(Kit.textButton(context, "Details") { log.visibility = if (log.visibility == View.GONE) View.VISIBLE else View.GONE }.apply { setPadding(0, 0, 0, 0); minHeight = dp(context, 40) }, Kit.lp(Kit.WRAP, Kit.WRAP))
            addView(log)
            visibility = View.GONE
        }
        root.addView(lastRun, Kit.lp(top = dp(this, 12)))
        root.isFocusableInTouchMode = true
        root.defaultFocusHighlightEnabled = false
        Kit.enter(root)
        Speaker.warm(this)
        if (Build.VERSION.SDK_INT >= 33 && !granted(Manifest.permission.POST_NOTIFICATIONS) && savedInstanceState == null && store.welcomed) {
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_NOTIFY)
        }
        current = this
    }

    /** Looks at the setup state again every two seconds while the screen is in front. */
    private val recheck = object : Runnable {
        override fun run() {
            if (isDestroyed) return
            showSetup()
            setup.postDelayed(this, 2000)
        }
    }

    override fun onPause() {
        setup.removeCallbacks(recheck)
        super.onPause()
    }

    private fun open(what: Class<out Activity>) = startActivity(Intent(this, what))

    /** The brand moment: a full-width card of live Drift with the 56 dp talk button in its calm middle. The whole card talks. */
    private fun hero(): View {
        aurora = Aurora(this).apply { intensity = 0.95f }
        heroButton = ImageView(this).apply {
            setImageResource(R.drawable.ic_parachute)
            // The same in both themes: a 56 dp circle in the primary colour, the canopy in on-primary.
            imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(context, R.color.on_primary))
            background = Kit.round(Kit.col(context, R.color.primary), dp(context, 28).toFloat())
        }
        val orb = FrameLayout(this).apply {
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 28).toFloat())
            clipToOutline = true
            addView(aurora, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
            addView(heroButton, FrameLayout.LayoutParams(dp(context, 56), dp(context, 56), Gravity.CENTER))
            foreground = Kit.pressable(context, 0, 28)
            contentDescription = "Talk to Parachute"
            isClickable = true
            isFocusable = true
            setOnClickListener { toggleAssistant() }
        }
        heroOrb = orb
        heroTitle = Kit.text(this, "", 16f).apply { gravity = Gravity.CENTER; maxLines = 2; ellipsize = TextUtils.TruncateAt.END }
        heroSub = Kit.soft(this, "").apply { gravity = Gravity.CENTER; maxLines = 2; ellipsize = TextUtils.TruncateAt.END }
        return Kit.column(this) {
            gravity = Gravity.CENTER_HORIZONTAL
            addView(orb, LinearLayout.LayoutParams(Kit.MATCH, dp(context, 180)))
            addView(heroTitle, Kit.lp(top = dp(context, 14), start = dp(context, 24), end = dp(context, 24)))
            addView(heroSub, Kit.lp(top = dp(context, 2), start = dp(context, 24), end = dp(context, 24)))
        }
    }

    /** "Or type it": a pill-shaped box with a send button. */
    private fun taskBox(): View {
        task = EditText(this).apply {
            id = android.R.id.edit // With an id, a draft survives a rotation.
            hint = "Or type what you need…"
            textSize = 16f
            background = null
            maxLines = 4
            setTextColor(Kit.col(context, R.color.on_surface))
            setHintTextColor(Kit.alpha(Kit.col(context, R.color.on_surface), 0.6f))
            imeOptions = EditorInfo.IME_ACTION_GO
            setRawInputType(android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_FLAG_CAP_SENTENCES)
            // The keyboard's Go, and Enter on a hardware keyboard, both run the task.
            setOnEditorActionListener { _, action, _ -> if (action == EditorInfo.IME_ACTION_GO) { runTyped(); true } else false }
            setOnKeyListener { _, code, event ->
                if (code == android.view.KeyEvent.KEYCODE_ENTER) { if (event.action == android.view.KeyEvent.ACTION_UP) runTyped(); true } else false
            }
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
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 28).toFloat())
            setPadding(dp(context, 20), dp(context, 4), dp(context, 6), dp(context, 4))
            minimumHeight = dp(context, 56)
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
        showRecent()
    }

    override fun onResume() {
        super.onResume()
        task.clearFocus()
        showSetup()
        // The system binds the accessibility service a moment after the app starts, and may rebind it: keep looking.
        setup.removeCallbacks(recheck)
        setup.postDelayed(recheck, 1500)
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
        // One Parachute mark and one Stop at the top: while the pill is shown, the bar underneath it is empty.
        val pillShown = state !is UiState.Hidden
        for (v in barViews) { v.visibility = if (pillShown) View.INVISIBLE else View.VISIBLE }
        // The pill has just come: Home goes back to its top, so the pill lies in the empty bar and not on the cards.
        if (pillShown && !pillWasShown) (recent.rootView.findViewById<View>(android.R.id.content) as? android.view.ViewGroup)?.getChildAt(0)?.let { (it as? android.widget.ScrollView)?.smoothScrollTo(0, 0) }
        pillWasShown = pillShown
        val open = AssistantService.isOpen
        var title = if (AssistantService.hears) "Listening for you" else if (open) "Tap to talk" else if (allSet) "Tap to talk, or hold the power button" else "Almost ready"
        var sub = if (open) "The pill stays on top of your apps until you close it." else if (allSet) "" else "Tap to finish the setup. It takes a minute."
        var icon = R.drawable.ic_parachute
        var level = 0f
        var speed = 0.25f
        var intensity = if (open) 1f else 0.9f
        when (state) {
            is UiState.Listening -> { title = state.partial.ifBlank { "Say what you need" }; sub = "Tap when you are done, or just stop talking."; level = state.level; intensity = 1f; speed = 0.5f }
            is UiState.Heard -> { title = "“${state.text}”"; sub = "On it."; speed = 0.9f; intensity = 1f }
            is UiState.Plan -> { title = "Here's the plan"; sub = state.summary }
            is UiState.Working -> { title = state.title.ifBlank { "Working…" }; sub = state.step; icon = R.drawable.ic_stop; speed = 1.1f; intensity = 1f }
            is UiState.Approval -> { title = "Waiting for you"; sub = state.action; icon = R.drawable.ic_stop }
            is UiState.Done -> { title = if (state.ok) "Done" else "Not done"; sub = state.result }
            is UiState.Error -> Problems.split(state.message).let { (head, rest) -> title = head; sub = rest }
            else -> Unit
        }
        if (TaskRunner.running) { icon = R.drawable.ic_stop; speed = 1.1f; if (state !is UiState.Working && state !is UiState.Approval) { title = "Working…"; sub = TaskRunner.lines().lastOrNull().orEmpty() } }
        heroTitle.text = title
        heroSub.text = sub
        heroSub.visibility = if (sub.isEmpty()) View.GONE else View.VISIBLE
        heroButton.setImageResource(icon)
        val p = dp(this, if (icon == R.drawable.ic_stop) 16 else 12)
        heroButton.setPadding(p, p, p, p)
        heroOrb.contentDescription = if (icon == R.drawable.ic_stop) "Stop" else "Talk to Parachute"
        aurora.level = level
        aurora.speed = speed
        aurora.intensity = intensity
    }

    /** The status line says "Ready" or the one step that is missing (a tap leads to it); a hint offers the assistant role. */
    private fun showSetup() {
        setup.removeAllViews()
        val missing = ArrayList<String>()
        if (!granted(Manifest.permission.RECORD_AUDIO)) missing.add("The microphone is not allowed")
        if (PhoneUseAccessibilityService.instance == null) missing.add("Accessibility is off")
        if (!SettingsStore(this).load().ready) missing.add("No AI key yet")
        allSet = missing.isEmpty()
        if (allSet && !AssistService.held(this)) {
            setup.addView(Kit.group(this) {
                addView(Kit.navRow(context, R.drawable.ic_l_assist, "Make Parachute your assistant", "Then holding the power button opens it anywhere") { startActivity(AssistService.settingsIntent()) })
            }, Kit.lp(top = dp(this, 16)))
        }
        // Everything is set up, but the last task ran into a wall (the key was refused, no connection): say that.
        standing = if (!allSet) null else if (!Problems.online(this) && !Problems.onThisPhone(SettingsStore(this).load().baseUrl)) Problems.noNetwork else Problems.last(this)?.takeIf { it.kind != dev.parachute.android.app.Problem.Kind.NO_NETWORK }
        val fine = allSet && standing == null
        val tone = if (fine) R.color.ok else R.color.warn
        statusLine.text = when {
            fine -> "Ready · microphone, accessibility and AI key are set"
            allSet -> standing?.title + (if (standing?.where == dev.parachute.android.app.Problem.Where.MODEL) ". Tap to fix." else ". " + standing?.fix)
            else -> missing.first() + (if (missing.size > 1) " · ${missing.size - 1} more" else "") + ". Tap to fix."
        }
        // Green only on the mark; the words stay in the text colour (a warning keeps its colour, it is a call to act).
        statusLine.setTextColor(Kit.col(this, if (fine) R.color.on_surface else tone))
        statusIcon.setImageResource(if (fine) R.drawable.ic_l_ok else R.drawable.ic_l_alert)
        statusIcon.imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(this, tone))
        showState(UiBus.current)
    }

    private fun granted(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** The hero button: stops a running task, else opens the assistant or, when it listens, ends the turn. */
    private fun toggleAssistant() {
        when {
            TaskRunner.running -> { dev.parachute.android.assist.PlanCheck.answer(false); TaskRunner.stop() }
            // Not set up yet: straight to the step that is missing, instead of an assistant that can only say so.
            !allSet && AssistantService.testAudio == null -> startActivity(Intent(this, OnboardingActivity::class.java).putExtra("step", if (granted(Manifest.permission.RECORD_AUDIO) && PhoneUseAccessibilityService.instance != null) 3 else -1))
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
        // Through the session, so the pill, the result and the follow-up listening are the same as for a spoken task.
        // Not taken (a task is still running): the words stay in the box.
        if (!AssistantService.task(this, text)) return
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(task.windowToken, 0)
        task.setText("")
    }

    private fun showLast() {
        val lines = TaskRunner.lines()
        log.text = lines.joinToString("\n")
        val end = lines.lastOrNull { it.startsWith("DONE") || it.startsWith("NOT DONE") || it.startsWith("STOPPED") }
        lastRun.visibility = if (lines.isEmpty()) View.GONE else View.VISIBLE
        // "DONE: …" is the log's wording; here it is a sentence.
        val last = end ?: lines.firstOrNull().orEmpty()
        val task = lines.firstOrNull { it.startsWith("task: ") }?.removePrefix("task: ").orEmpty()
        // The log's reason ("why: …") only tells how the run ended; the words shown are the core's sentence.
        val why = lines.lastOrNull { it.startsWith("why: ") }?.removePrefix("why: ").orEmpty()
        lastSummary.text = when {
            last.startsWith("NOT DONE") -> Kit.humanResult(false, false, why, text = last.substringAfter(":"))
            last.startsWith("DONE") -> Kit.humanResult(true, false, "", task, text = last.substringAfter(":"))
            last.startsWith("STOPPED") -> "Stopped"
            else -> last.removePrefix("task: ")
        }
    }

    /** The last three different requests (files/runs.jsonl, written by TaskRunner) as rows: request, then time and result; a tap runs it again. */
    private fun showRecent() {
        recent.removeAllViews()
        // One row per request (its newest run), so asking the same thing three times does not fill the list with one line.
        val runs = History.last(this, 30).distinctBy { it.optString("task").trim().lowercase().replace(Regex("\\s+"), " ") }.take(3)
        if (runs.isEmpty()) return
        recent.addView(Kit.label(this, "Recent"), Kit.lp(top = dp(this, 20), start = dp(this, 16), bottom = dp(this, 8)))
        recent.addView(Kit.group(this) {
            for (run in runs) {
                val ok = run.optBoolean("ok")
                val stopped = run.optBoolean("stopped")
                val task = run.optString("task")
                val icon = if (ok) R.drawable.ic_l_ok else if (stopped) R.drawable.ic_l_minus else R.drawable.ic_l_alert
                // One line here: the short form of a refusal (the Last run card below has the whole sentence).
                val what = Kit.humanResult(ok, stopped, run.optString("summary"), task, run.optString("text")).let { listOf("Not done · you said no", "Not done · no answer").firstOrNull { short -> it.startsWith(short) } ?: it }
                val detail = listOfNotNull(Kit.ago(run.optLong("at")), what).joinToString(" · ")
                addView(Kit.line(context, icon, task.replaceFirstChar { it.uppercase() }, detail, Kit.icon(context, R.drawable.ic_l_replay, R.color.on_surface_variant, 20),
                    iconTint = if (ok) R.color.ok else if (stopped) R.color.on_surface_variant else R.color.warn) { AssistantService.task(context, task) }.apply {
                    contentDescription = "Run again: $task"
                    (findViewWithTag<TextView>("title"))?.apply { maxLines = 1; ellipsize = TextUtils.TruncateAt.END }
                    // The result is what the row is for: it gets two lines, so an answer or a question is not cut.
                    (findViewWithTag<TextView>("sub"))?.apply { maxLines = 2; ellipsize = TextUtils.TruncateAt.END }
                })
            }
        })
    }

    override fun onLine(line: String) = showLast()

    override fun onRunning(running: Boolean) {
        showState(UiBus.current)
        // Hand the screen back to the app the task is about; progress stays on the pill and in the notification.
        if (running) moveTaskToBack(true)
    }

    override fun onResult(result: JSONObject) { showLast(); showRecent() }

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
