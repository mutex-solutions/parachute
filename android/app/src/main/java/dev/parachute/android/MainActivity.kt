package dev.parachute.android

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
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
import android.widget.Toast
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Aurora
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.app.Problems
import dev.parachute.android.assist.AssistService
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject

/**
 * Home. The hero opens the assistant (the pill then stays on top of every app until it is closed) and mirrors what
 * the assistant is doing; under it, a box for a typed task, one offer to make the phone readier, the last requests
 * with their results. Settings and Help are in the bar.
 */
class MainActivity : Activity(), TaskRunner.Listener {
    private lateinit var aurora: Aurora
    private lateinit var heroButton: ImageView
    private lateinit var heroTitle: TextView
    private lateinit var heroSub: TextView
    private lateinit var statusRow: View
    private lateinit var statusLine: TextView
    private lateinit var statusIcon: ImageView
    private lateinit var heroOrb: View
    /** What stands in the top bar. The pill lands exactly there, so the bar is cleared while the pill is shown. */
    private val barViews = ArrayList<View>()
    private var allSet = false
    /** What is missing and why it is needed, while [allSet] is false. */
    private var missingIcon = R.drawable.ic_l_alert
    private var missing = "Almost ready" to "Tap to finish the setup."
    private var pillWasShown = false
    /** A failure that stands in the way of every task, from the last run ([Problems.last]). */
    private var standing: dev.parachute.android.app.Problem? = null
    private lateinit var recent: LinearLayout
    private lateinit var task: EditText
    private lateinit var setup: LinearLayout
    /** What [setup] shows now, so it is drawn again only when that changes. */
    private var offered = ""
    /** The Recent row that is open, by its time. */
    private var openRun = 0L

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
            addView(Kit.iconButton(context, R.drawable.ic_l_gear, "Settings") { open(SettingsActivity::class.java) }.also { barViews.add(it) })
            addView(Kit.iconButton(context, R.drawable.ic_l_help, "Help") { open(HelpActivity::class.java) }.also { barViews.add(it) })
        })
        statusIcon = Kit.icon(this, R.drawable.ic_l_ok, R.color.ok, 20)
        statusLine = Kit.text(this, "", 14f, R.color.ok)
        statusRow = Kit.row(this) {
            minimumHeight = dp(context, 48)
            addView(statusIcon, Kit.lp(dp(context, 20), dp(context, 20), start = dp(context, 8), end = dp(context, 10)))
            addView(statusLine, Kit.lp(0, Kit.WRAP, 1f, end = dp(context, 12)))
            setOnClickListener {
                if (standing?.where == dev.parachute.android.app.Problem.Where.MODEL) startActivity(Intent(context, SettingsActivity::class.java).putExtra("page", "model"))
            }
        }
        root.addView(statusRow)
        root.addView(hero(), Kit.lp(top = dp(this, 12)))
        root.addView(taskBox(), Kit.lp(top = dp(this, 20)))
        setup = Kit.column(this)
        root.addView(setup)
        recent = Kit.column(this)
        root.addView(recent)
        root.isFocusableInTouchMode = true
        root.defaultFocusHighlightEnabled = false
        Kit.enter(root)
        Speaker.warm(this)
        current = this
        if (savedInstanceState == null) talkIfCalled()
    }

    /**
     * "Hey Google, open Parachute" is the one way Android gives an app to be opened without a touch. Google's
     * assistant only opens the app, so the app starts listening itself. (Who called is a hint any app could fake; it
     * opens no more than the talk entry, which any app may start anyway.)
     */
    private fun talkIfCalled() {
        if (referrer?.host == GOOGLE_APP && dev.parachute.android.assist.Entry.setUp(this)) startActivity(dev.parachute.android.assist.Entry.intent(this, "google"))
    }

    override fun onNewIntent(intent: Intent?) {
        super.onNewIntent(intent)
        setIntent(intent) // [getReferrer] reads the activity's intent: the newest one counts.
        talkIfCalled()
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

    /** The brand moment: a full-width card of live Drift with the 64 dp talk button in its calm middle. The whole card talks. */
    private fun hero(): View {
        aurora = Aurora(this).apply { intensity = 0.95f }
        heroButton = ImageView(this).apply {
            setImageResource(R.drawable.ic_parachute)
            // The same in both themes: a 64 dp circle in the primary colour, the microphone in on-primary.
            imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(context, R.color.on_primary))
            background = Kit.round(Kit.col(context, R.color.primary), dp(context, 32).toFloat())
        }
        val orb = FrameLayout(this).apply {
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 28).toFloat())
            clipToOutline = true
            addView(aurora, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
            addView(heroButton, FrameLayout.LayoutParams(dp(context, 64), dp(context, 64), Gravity.CENTER))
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
            addView(orb, LinearLayout.LayoutParams(Kit.MATCH, dp(context, if (resources.configuration.screenHeightDp < 480) 96 else 180)))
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
            setHintTextColor(Kit.col(context, R.color.on_surface_variant))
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
        // Nothing to send yet: a quiet button, so the page has one loud one.
        fun ready(on: Boolean) {
            send.isEnabled = on
            send.background = Kit.pressable(this, if (on) Kit.col(this, R.color.primary) else Kit.alpha(Kit.col(this, R.color.on_surface), 0.1f), 22, Kit.col(this, R.color.on_primary))
            send.imageTintList = android.content.res.ColorStateList.valueOf(if (on) Kit.col(this, R.color.on_primary) else Kit.alpha(Kit.col(this, R.color.on_surface), 0.45f))
        }
        ready(false)
        task.addTextChangedListener(object : android.text.TextWatcher {
            override fun beforeTextChanged(t: CharSequence?, a: Int, b: Int, c: Int) = Unit
            override fun onTextChanged(t: CharSequence?, a: Int, b: Int, c: Int) = Unit
            override fun afterTextChanged(t: android.text.Editable?) = ready(!t.isNullOrBlank())
        })
        // While nothing can run, the whole box leads to what is missing.
        return Kit.row(this) {
            setOnClickListener { if (!task.isEnabled) fixSetup() }
            isClickable = false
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
        if (pillShown && !pillWasShown) Kit.scroller(recent)?.smoothScrollTo(0, 0)
        pillWasShown = pillShown
        val open = AssistantService.isOpen
        // Only a promise that holds: the power button opens Parachute only while it is the phone's assistant.
        var title = if (open) "Parachute is open" else if (allSet) "Tap to talk" else missing.first
        var sub = if (open) if (AssistantService.hears) "Still listening. Just say what you need next." else "Tap to talk again." else if (!allSet) missing.second else if (AssistService.held(this)) "Or hold the power button in any app" else "Say it in your own words."
        // What a tap on it is about: talking, or the thing that is missing.
        var icon = if (allSet || open) R.drawable.ic_l_mic else missingIcon
        var says = "Talk to Parachute"
        var level = 0f
        var speed = 0.25f
        var intensity = if (open) 1f else 0.9f
        when (state) {
            is UiState.Listening -> { title = state.partial.ifBlank { "Say what you need" }; sub = "Tap when you are done, or just stop talking."; icon = R.drawable.ic_check; says = "Done talking"; level = state.level; intensity = 1f; speed = 0.5f }
            is UiState.Heard -> { title = "“${state.text}”"; sub = "On it."; speed = 0.9f; intensity = 1f }
            is UiState.Plan -> { title = "Here is the plan"; sub = state.summary; icon = R.drawable.ic_stop; says = "Cancel the plan" }
            is UiState.Working -> { title = state.title.ifBlank { "Working…" }; sub = state.step.ifBlank { "Thinking…" }; icon = R.drawable.ic_stop; speed = 1.1f; intensity = 1f }
            is UiState.Approval -> { title = "Waiting for your answer on the pill"; sub = "No answer means no."; icon = R.drawable.ic_stop }
            is UiState.Done -> { title = if (state.ok) "Done" else if (state.result.startsWith("Stopped")) "Stopped" else "Not done"; sub = state.result.trim().let { r -> if (r.trimEnd('.') == title) "" else r.removePrefix("Not done.").trim() } }
            is UiState.Error -> Problems.split(state.message).let { (head, rest) -> title = head; sub = rest }
            else -> Unit
        }
        if (TaskRunner.running) { icon = R.drawable.ic_stop; speed = 1.1f; if (state !is UiState.Plan) says = "Stop"; if (state !is UiState.Working && state !is UiState.Approval && state !is UiState.Plan) { title = "Working…"; sub = "" } }
        // One place says it. While the pill is shown it and the big card do ("Ready" would contradict "Listening"); a
        // missing permission is the big card's own text. Under the pill the line keeps its place, so nothing moves.
        statusRow.visibility = if (pillShown) View.INVISIBLE else if (!allSet) View.GONE else View.VISIBLE
        heroTitle.text = title
        heroSub.text = sub
        // Never gone: the box below must not jump each time the words change.
        heroSub.visibility = if (sub.isEmpty()) View.INVISIBLE else View.VISIBLE
        heroButton.setImageResource(icon)
        val p = dp(this, if (icon == R.drawable.ic_stop) 20 else 16)
        heroButton.setPadding(p, p, p, p)
        heroOrb.contentDescription = says
        aurora.level = level
        aurora.speed = speed
        aurora.intensity = intensity
    }

    /** The status line says "Ready" or what stood in the way of the last run; a missing step is told by the big card; under the box, one offer at a time. */
    private fun showSetup() {
        val mic = granted(Manifest.permission.RECORD_AUDIO)
        val access = PhoneUseAccessibilityService.instance != null
        val key = SettingsStore(this).load().ready
        allSet = mic && access && key
        missingIcon = if (key && mic) R.drawable.ic_l_access else if (key && access) R.drawable.ic_l_mic else if (access && mic) R.drawable.ic_l_key else R.drawable.ic_l_alert
        canType(access && key)
        missing = when {
            key && mic -> "Turn on accessibility" to "Tap to turn it on. Parachute needs it to act."
            key && access -> "Allow the microphone" to "Tap to allow it, or type below."
            access && mic -> "Add your AI key" to "Parachute thinks with an AI model you choose."
            else -> "Almost ready" to "Tap to finish the setup."
        }
        offer()
        // Everything is set up, but the last task ran into a wall (the key was refused, no connection): say that.
        standing = if (!allSet) null else if (!Problems.online(this) && !Problems.onThisPhone(SettingsStore(this).load().baseUrl)) Problems.noNetwork else Problems.last(this)?.takeIf { it.kind != dev.parachute.android.app.Problem.Kind.NO_NETWORK }
        val fine = allSet && standing == null
        val tone = if (fine) R.color.ok else R.color.warn
        statusLine.text = when {
            fine -> "Ready"
            else -> standing?.title.orEmpty() + (if (standing?.where == dev.parachute.android.app.Problem.Where.MODEL) " · Tap to fix" else "")
        }
        statusRow.isClickable = standing?.where == dev.parachute.android.app.Problem.Where.MODEL
        // Green only on the mark; the words stay in the text colour (a warning keeps its colour, it is a call to act).
        statusLine.setTextColor(Kit.col(this, if (fine) R.color.on_surface else tone))
        statusIcon.setImageResource(if (fine) R.drawable.ic_l_ok else R.drawable.ic_l_alert)
        statusIcon.imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(this, tone))
        showState(UiBus.current)
    }

    /**
     * What would make a ready phone better, one card at a time: the notifications (progress and Stop), then the
     * power button. Asked for here, by a tap, and not by a system dialog that jumps up when the app opens. Drawn
     * only when it changes, so a finger or TalkBack does not lose the card under it.
     */
    private fun offer() {
        val notes = getSystemService(android.app.NotificationManager::class.java).areNotificationsEnabled()
        val now = if (!allSet) "" else if (!notes) "notifications" else if (!AssistService.held(this)) "assistant" else ""
        if (now == offered) return
        offered = now
        setup.removeAllViews()
        val row = when (now) {
            "notifications" -> Kit.navRow(this, R.drawable.ic_l_bell, "Turn on notifications", "See progress and stop it from any app") { askNotifications() }
            "assistant" -> Kit.navRow(this, R.drawable.ic_l_assist, "Use the power button", "Make Parachute your digital assistant") { runCatching { startActivity(AssistService.settingsIntent()) } }
            else -> return
        }
        setup.addView(Kit.group(this) { addView(row) }, Kit.lp(top = dp(this, 16)))
    }

    private fun askNotifications() {
        val settings = Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, packageName)
        // Android shows its dialog only until it was refused twice; after that only the settings page helps.
        val prefs = getSharedPreferences("app", MODE_PRIVATE)
        if (Build.VERSION.SDK_INT >= 33 && (!prefs.getBoolean("asked_notify", false) || shouldShowRequestPermissionRationale(Manifest.permission.POST_NOTIFICATIONS))) {
            prefs.edit().putBoolean("asked_notify", true).apply()
            requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQ_NOTIFY)
        } else runCatching { startActivity(settings) }
    }

    /** One permission is off again: its own explanation. A phone that is not set up: the setup. */
    private fun fixSetup() {
        val mic = granted(Manifest.permission.RECORD_AUDIO)
        val access = PhoneUseAccessibilityService.instance != null
        val key = SettingsStore(this).load().ready
        when {
            key && mic && !access -> PermissionActivity.show(this, PermissionActivity.ACCESSIBILITY)
            key && access && !mic -> askMicrophone()
            else -> startActivity(Intent(this, OnboardingActivity::class.java).putExtra("step", if (mic && access) 3 else -1))
        }
    }

    /** Without accessibility or a key no request can run: the box says so instead of taking words it cannot use. */
    private fun canType(on: Boolean) {
        if (task.isEnabled == on) return
        task.isEnabled = on
        task.isClickable = on
        task.isLongClickable = on
        task.hint = if (on) "Or type what you need…" else "Not ready yet"
        (task.parent as View).isClickable = !on
    }

    private fun askMicrophone() = requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), REQ_MIC)

    private fun granted(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** The hero button: stops a running task, else opens the assistant or, when it listens, ends the turn. */
    private fun toggleAssistant() {
        when {
            TaskRunner.running -> { dev.parachute.android.assist.PlanCheck.answer(false); TaskRunner.stop() }
            // Not set up yet: straight to the step that is missing, instead of an assistant that can only say so.
            !allSet && AssistantService.testAudio == null -> fixSetup()
            AssistantService.isOpen -> UiBus.act(dev.parachute.android.ui.UiAction.TapToTalk)
            else -> AssistantService.open(this, "app")
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        showSetup()
        if (requestCode != REQ_MIC || grantResults.isEmpty()) return
        // Refused, now or for good (then Android shows no dialog at all): say what it is for and where it is.
        if (grantResults[0] == PackageManager.PERMISSION_GRANTED) toggleAssistant() else PermissionActivity.show(this, PermissionActivity.MICROPHONE)
    }

    private fun runTyped() {
        val text = task.text.toString().trim()
        if (text.isEmpty()) return
        // Without accessibility or a key nothing can run: lead there and keep the words. (Without the microphone it can.)
        if (PhoneUseAccessibilityService.instance == null || !SettingsStore(this).load().ready) return fixSetup()
        // Through the session, so the pill, the result and the follow-up listening are the same as for a spoken task.
        // Not taken (a task is still running): the words stay in the box.
        if (!AssistantService.task(this, text)) return
        getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(task.windowToken, 0)
        task.setText("")
    }

    /**
     * The last three different requests (files/runs.jsonl, written by TaskRunner): request, then time and result. A
     * tap opens the row with the whole result; only the round button and "Run again" run it, so a request like
     * "Delete the alarm" cannot start by a stray tap. Without any run yet: three things to try.
     */
    private fun showRecent() {
        recent.removeAllViews()
        // One row per request (its newest run), so asking the same thing three times does not fill the list with one line.
        val runs = History.last(this, 30).distinctBy { request(it).trim().lowercase().replace(Regex("\\s+"), " ") }.take(3)
        Kit.section(recent, if (runs.isEmpty()) "Try saying" else "Recent")
        recent.addView(Kit.group(this) {
            if (runs.isEmpty()) for (idea in listOf("Set a timer for 5 minutes", "Turn on dark theme", "What is my battery level?")) {
                // Into the box, not straight to work: the user reads it, changes it, sends it.
                addView(Kit.line(context, R.drawable.ic_l_wave, "“$idea”") { task.setText(idea); task.requestFocus(); task.setSelection(idea.length); Kit.scroller(recent)?.smoothScrollTo(0, 0) })
            }
            for (run in runs) addView(recentRow(run, newest = run === runs.first()))
        })
    }

    /** All of the request, as it ran; the row's title is only its first line. (Older entries have no more than that.) */
    private fun request(run: JSONObject) = run.optString("request").ifBlank { run.optString("task") }

    /** One request. Closed: a line each for the request and its result. Open: both in full, "Run again", and for the last run its steps. */
    private fun recentRow(run: JSONObject, newest: Boolean): View {
        val ok = run.optBoolean("ok")
        val stopped = run.optBoolean("stopped")
        val title = run.optString("task")
        val request = request(run)
        val icon = if (ok) R.drawable.ic_l_ok else if (stopped) R.drawable.ic_l_minus else R.drawable.ic_l_alert
        val ago = Kit.ago(run.optLong("at"))?.replaceFirstChar { it.uppercase() }
        val brief = Kit.humanResult(ok, stopped, run.optString("summary"), title, run.optString("text")).let { if (it.startsWith("Not done · you said no")) "Not done · you said no" else if (it.startsWith("Not done · no answer")) "Not done · no answer" else it }
        // The whole sentence, also of a problem, whose short form is only its headline.
        val whole = run.optString("text").trim().takeIf { !stopped && Problems.isLine(it) } ?: Kit.humanResult(ok, stopped, run.optString("summary"), title, run.optString("text"))
        val more = actions(request, if (newest) TaskRunner.steps() else emptyList())
        val again = Kit.iconButton(this, R.drawable.ic_l_replay, "Run again: $title", R.color.on_surface_variant) { AssistantService.task(this, request) }
        val both = Kit.column(this)
        lateinit var line: LinearLayout
        fun show(open: Boolean) {
            more.visibility = if (open) View.VISIBLE else View.GONE
            again.visibility = if (open) View.GONE else View.VISIBLE
            // With large text one line would cut the word that matters.
            val few = if (resources.configuration.fontScale > 1.15f) 2 else 1
            line.findViewWithTag<TextView>("title").maxLines = if (open) Int.MAX_VALUE else 2
            line.findViewWithTag<TextView>("sub").apply {
                maxLines = if (open) Int.MAX_VALUE else few
                text = listOfNotNull(ago, if (open && whole.contains(". ")) whole else (if (open) whole else brief).removeSuffix(".")).joinToString(" · ")
            }
            line.stateDescription = if (open) "Open" else "Closed"
        }
        line = Kit.line(this, icon, title.replaceFirstChar { it.uppercase() }, brief, again, iconTint = if (ok) R.color.ok else if (stopped) R.color.on_surface_variant else R.color.warn) {
            val open = more.visibility != View.VISIBLE
            Kit.morph(Kit.scroller(recent) ?: recent)
            openRun = if (open) run.optLong("at") else 0L
            show(open)
        }.apply { setPadding(paddingLeft, paddingTop, dp(context, 4), paddingBottom) }
        for (tag in listOf("title", "sub")) line.findViewWithTag<TextView>(tag).ellipsize = TextUtils.TruncateAt.END
        both.addView(line)
        both.addView(more)
        show(openRun != 0L && openRun == run.optLong("at"))
        return both
    }

    /** What an open row offers. */
    private fun actions(request: String, steps: List<String>): View = Kit.column(this) {
        setBackgroundColor(Kit.col(context, R.color.surface))
        setPadding(dp(context, 60), 0, dp(context, 16), dp(context, 12))
        val list = Kit.column(context) {
            visibility = View.GONE
            steps.forEachIndexed { i, step -> addView(Kit.text(context, "${i + 1}.  $step", 14f, R.color.on_surface_variant), Kit.lp(top = dp(context, 4))) }
            // The full log is for a bug report, not for reading here.
            addView(Kit.textButton(context, "Copy log") {
                getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Parachute log", TaskRunner.lines().joinToString("\n")))
                announceCopied()
            }.apply { textSize = 14f; minHeight = dp(context, 48); gravity = Gravity.CENTER_VERTICAL; setPadding(0, 0, dp(context, 16), 0) })
        }
        addView(Kit.row(context) {
            addView(Kit.smallButton(context, "Run again", primary = false) { AssistantService.task(context, request) })
            if (steps.isNotEmpty()) addView(Kit.textButton(context, "Show steps") {}.apply {
                textSize = 14f
                minHeight = dp(context, 48)
                // From the start, not centred: the words change under a transition, which would cut the last letter.
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(context, 16), 0, dp(context, 16), 0)
                setOnClickListener {
                    val show = list.visibility == View.GONE
                    Kit.morph(Kit.scroller(recent) ?: recent)
                    list.visibility = if (show) View.VISIBLE else View.GONE
                    text = if (show) "Hide steps" else "Show steps"
                }
            }, Kit.lp(Kit.WRAP, Kit.WRAP, start = dp(context, 4)))
        })
        addView(list, Kit.lp(top = dp(context, 4)))
    }

    /** Android 13 and later show the copied text themselves. */
    private fun announceCopied() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) Toast.makeText(this, "Copied", Toast.LENGTH_SHORT).show()
    }

    override fun onLine(line: String) = Unit

    override fun onRunning(running: Boolean) {
        showState(UiBus.current)
        // Hand the screen back to the app the task is about; progress stays on the pill and in the notification.
        if (running) moveTaskToBack(true)
    }

    override fun onResult(result: JSONObject) = showRecent()

    /** Test hook: type [text] and press Run. */
    fun runForTest(text: String) {
        task.setText(text)
        runTyped()
    }

    companion object {
        private const val REQ_MIC = 1
        private const val REQ_NOTIFY = 3

        /** Google's assistant, when it opens an app because the user said so. */
        private const val GOOGLE_APP = "com.google.android.googlequicksearchbox"

        /** The activity on screen, for the debug build's receiver. */
        @Volatile
        var current: MainActivity? = null
            private set
    }
}
