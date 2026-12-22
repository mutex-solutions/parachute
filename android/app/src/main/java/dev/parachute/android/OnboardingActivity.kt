package dev.parachute.android

import android.Manifest
import android.app.Activity
import android.app.StatusBarManager
import android.content.ComponentName
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Aurora
import dev.parachute.android.app.Kit
import dev.parachute.android.app.PillDemo
import dev.parachute.android.app.SetupForm
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.assist.AssistService
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.assist.ParachuteTile

/**
 * The welcome screen (LAB/design/spec.md §6.3), built to get from a fresh install to a listening assistant in under
 * a minute: a hero with the live smoke, a progress line ("1 of 3 done"), then the three needed steps as rows
 * (microphone, accessibility, key), and, optional, the assistant role and the Quick Settings tile.
 *
 * The key step is the shared [SetupForm]: open until the model has answered once, then folded away. One button at
 * the bottom does the next thing ("Allow the microphone" → "Turn on accessibility" → "Start talking"). When
 * accessibility is switched on in the phone's settings, this screen comes back to the front by itself. Every step
 * can be left for later; Home shows what is missing.
 */
class OnboardingActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var steps: LinearLayout
    private lateinit var extras: LinearLayout
    private lateinit var form: SetupForm
    private lateinit var next: TextView
    private lateinit var demo: TextView
    private lateinit var later: TextView
    private lateinit var progress: LinearLayout
    private lateinit var progressText: TextView
    private var modelOpen = false
    /** The last test of the saved key failed. */
    private var failed = false
    private var scrollToForm = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = SettingsStore(this)
        modelOpen = savedInstanceState?.getBoolean("model") ?: !modelOk()
        scrollToForm = savedInstanceState == null && intent.getIntExtra("step", -1) == 3
        val root = Kit.screen(this, null, back = store.welcomed)
        root.addView(hero(), Kit.lp(Kit.MATCH, dp(this, 120)))
        root.addView(Kit.display(this, "Set up Parachute"), Kit.lp(top = dp(this, 20), start = dp(this, 4)))
        root.addView(Kit.soft(this, "One key is enough. Everything else has a working default."), Kit.lp(top = dp(this, 2), start = dp(this, 4)))
        progress = Kit.row(this)
        progressText = Kit.text(this, "", 14f, R.color.primary, medium = true)
        root.addView(Kit.row(this) {
            addView(progress, Kit.lp(0, dp(context, 6), 1f))
            addView(progressText, Kit.lp(Kit.WRAP, Kit.WRAP, start = dp(context, 12)))
        }, Kit.lp(top = dp(this, 16), start = dp(this, 4), end = dp(this, 4), bottom = dp(this, 12)))
        steps = Kit.column(this)
        root.addView(steps)
        form = SetupForm(this, store) { ok -> failed = !ok; show() }
        root.addView(form.view, Kit.lp(top = dp(this, 4)))
        next = Kit.filledButton(this, "") { doNext() }
        root.addView(next, Kit.lp(top = dp(this, 8)))
        root.addView(Kit.label(this, "Shortcuts · optional"), Kit.lp(top = dp(this, 20), start = dp(this, 8), bottom = dp(this, 8)))
        extras = Kit.column(this)
        root.addView(extras)
        demo = Kit.tonalButton(this, "Try the demo · no AI") { store.welcomed = true; PillDemo.play(this) }
        root.addView(Kit.row(this) {
            addView(Kit.tonalButton(context, "Run self-test") { finishFlow(SelfTestActivity::class.java) }, Kit.lp(0, Kit.WRAP, 1f, end = dp(context, 6)))
            addView(demo, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 6)))
        }, Kit.lp(top = dp(this, 8)))
        later = Kit.textButton(this, "Finish later") { finishFlow() }
        root.addView(later, Kit.lp(top = dp(this, 4)))
        Kit.enter(root)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean("model", modelOpen)
    }

    override fun onResume() {
        super.onResume()
        show()
        // The system binds the accessibility service a moment after its switch is turned on; look again.
        steps.postDelayed({ if (!isDestroyed) show() }, 1200)
    }

    override fun onPause() {
        if (modelOpen) form.save()
        super.onPause()
    }

    override fun onDestroy() {
        PhoneUseAccessibilityService.onConnected = null
        form.dispose()
        super.onDestroy()
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        store.welcomed = true
        @Suppress("DEPRECATION") super.onBackPressed()
    }

    private fun finishFlow(then: Class<out Activity>? = null, talk: Boolean = false) {
        if (modelOpen) form.save()
        store.welcomed = true
        if (then != null) startActivity(Intent(this, then))
        // Home, not the system's accessibility page that was opened from here and still lies under this screen.
        if (talk) startActivity(Intent(this, MainActivity::class.java))
        if (talk) AssistantService.open(this, "welcome")
        finish()
    }

    private fun micOk() = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
    /** On in the system's list counts: the system binds the service a moment after the switch. */
    private fun accessOk() = PhoneUseAccessibilityService.instance != null ||
        (Settings.Secure.getString(contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES) ?: "")
            .contains("$packageName/")
    /** A key and a model are saved; while the form is open, only once the model has answered the test. */
    private fun modelOk() = store.load().ready && store.modelTested
    private fun ready() = micOk() && accessOk() && modelOk()

    /** The brand moment: a card of live Drift with the canopy in its calm middle. */
    private fun hero(): View = FrameLayout(this).apply {
        background = Kit.round(Kit.col(context, R.color.surface), dp(context, 28).toFloat())
        clipToOutline = true
        addView(Aurora(context).apply { intensity = 1f; speed = 0.4f }, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
        addView(Kit.icon(context, R.drawable.ic_parachute, R.color.on_surface, 48), FrameLayout.LayoutParams(dp(context, 48), dp(context, 48), Gravity.CENTER))
    }

    /** One step, a card of its own: round icon, title, one sentence, and a button that becomes a green "Done". */
    private fun step(icon: Int, title: String, sentence: String, done: Boolean, action: String, optional: Boolean = false, onClick: () -> Unit) {
        (if (optional) extras else steps).addView(Kit.row(this) {
            minimumHeight = dp(context, 68)
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 20).toFloat())
            setPadding(dp(context, 14), dp(context, 12), dp(context, 12), dp(context, 12))
            if (done && !optional) addView(Kit.badge(context, R.drawable.ic_check, bgId = R.color.ok, fgId = R.color.bg)) else addView(Kit.badge(context, icon))
            addView(Kit.column(context) {
                addView(Kit.text(context, title, 16f))
                addView(Kit.soft(context, sentence), Kit.lp(top = dp(context, 1)))
            }, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 14), end = dp(context, 10)))
            if (done) {
                addView(Kit.text(context, "Done", 14f, R.color.ok, medium = true).apply {
                    gravity = Gravity.CENTER
                    minHeight = dp(context, 40)
                    setPadding(dp(context, 14), 0, dp(context, 14), 0)
                    background = Kit.pressable(context, 0, 20)
                    setOnClickListener { onClick() }
                })
            } else {
                // The loud button is the one at the bottom; a row's own button is the quiet way to the same thing.
                addView(Kit.smallButton(context, action, primary = false, onClick = onClick))
            }
        }, Kit.lp(bottom = dp(this, 8)))
    }

    private fun askMic() {
        if (!micOk()) requestPermissions(listOfNotNull(Manifest.permission.RECORD_AUDIO, if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null).toTypedArray(), 1)
    }

    /** Opens the phone's accessibility settings; when the switch is turned on there, this screen returns by itself. */
    private fun askAccess() {
        PhoneUseAccessibilityService.onConnected = { service ->
            runCatching { service.startActivity(Intent(service, OnboardingActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_REORDER_TO_FRONT or Intent.FLAG_ACTIVITY_SINGLE_TOP)) }
        }
        startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
    }

    private fun toggleModel() {
        if (modelOpen) form.save()
        modelOpen = !modelOpen
        scrollToForm = modelOpen
        show()
    }

    /** The one button at the bottom: the next missing step, or "Start talking" when all three are there. */
    private fun doNext() = when {
        !micOk() -> askMic()
        !accessOk() -> askAccess()
        !modelOk() -> toggleModel()
        else -> finishFlow(talk = true)
    }

    private fun show() {
        if (scrollToForm) {
            scrollToForm = false
            form.view.post { ((window.decorView.findViewById<View>(android.R.id.content) as? android.view.ViewGroup)?.getChildAt(0) as? android.widget.ScrollView)?.smoothScrollTo(0, form.view.top - dp(this, 40)) }
        }
        steps.removeAllViews()
        extras.removeAllViews()
        step(R.drawable.ic_l_mic, "Microphone", "Only on while the pill is open", micOk(), "Allow") { askMic() }
        step(R.drawable.ic_l_access, "Accessibility", "Reads and taps the screen for you", accessOk(), "Turn on") { askAccess() }
        if (!accessOk() && micOk()) steps.addView(Kit.soft(this, "In the list, tap “Parachute” and switch it on. You come back here by yourself. Greyed out? App info → ⋮ → Allow restricted settings.").apply { maxLines = 3 }, Kit.lp(start = dp(this, 16), end = dp(this, 16), bottom = dp(this, 12)))
        val saved = store.load().ready
        step(R.drawable.ic_l_key, "Your AI key", if (saved) modelLine() + (if (modelOk()) "" else if (failed) " · not working yet" else " · not tested yet") else "It stays on this phone, encrypted", modelOk(), if (modelOpen) "Close" else if (saved) "Test" else "Add") { toggleModel() }
        form.view.visibility = if (modelOpen) View.VISIBLE else View.GONE
        step(R.drawable.ic_l_assist, "Default assistant", "Hold the power button to talk", AssistService.held(this), "Set", optional = true) {
            startActivity(AssistService.settingsIntent())
        }
        if (Build.VERSION.SDK_INT >= 33) step(R.drawable.ic_l_toggle, "Quick Settings tile", "One tap in the shade to talk or stop", tileAdded, "Add", optional = true) { addTile() }
        Kit.enable(demo, accessOk())
        val done = listOf(micOk(), accessOk(), modelOk()).count { it }
        progress.removeAllViews()
        for (i in 0 until 3) progress.addView(View(this).apply {
            background = Kit.round(Kit.col(context, if (i < done) R.color.primary else R.color.surface_high), dp(context, 3).toFloat())
        }, Kit.lp(0, dp(this, 6), 1f, end = if (i < 2) dp(this, 6) else 0))
        progressText.text = if (done == 3) "All set" else "$done of 3 done"
        next.text = when {
            !micOk() -> "Allow the microphone"
            !accessOk() -> "Turn on accessibility"
            !modelOk() -> if (store.load().ready) "Test your key" else "Add your key"
            else -> "Start talking"
        }
        // One loud button at a time: the form has its own until the model answers.
        next.visibility = if (modelOpen && !modelOk()) View.GONE else View.VISIBLE
        later.visibility = if (ready()) View.GONE else View.VISIBLE
    }

    /** The saved model in a few words: "Anthropic · claude-sonnet-5-6". */
    private fun modelLine() = store.load().let { "${if (it.baseUrl.isNotBlank()) "Your own address" else if (it.api == "openai") "OpenAI" else "Anthropic"} · ${it.model}" }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        show()
    }

    private var tileAdded: Boolean
        get() = getSharedPreferences("app", MODE_PRIVATE).getBoolean("tile_added", false)
        set(v) = getSharedPreferences("app", MODE_PRIVATE).edit().putBoolean("tile_added", v).apply()

    private fun addTile() {
        if (Build.VERSION.SDK_INT < 33) return
        runCatching {
            getSystemService(StatusBarManager::class.java).requestAddTileService(
                ComponentName(this, ParachuteTile::class.java), "Parachute", Icon.createWithResource(this, R.drawable.ic_parachute_small), mainExecutor,
            ) { result ->
                if (result == StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED || result == StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED) {
                    tileAdded = true
                    show()
                }
            }
        }
    }
}
