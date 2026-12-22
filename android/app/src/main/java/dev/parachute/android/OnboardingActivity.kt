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
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Aurora
import dev.parachute.android.app.Kit
import dev.parachute.android.app.PillDemo
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.assist.AssistService
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.assist.ParachuteTile
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * The welcome screen (LAB/design/spec.md §6.3): a hero with the live smoke, then the steps as rows, each with one
 * sentence and a button that becomes "Done ✓": microphone, accessibility, model and key (with Test), and, optional,
 * the assistant role and the Quick Settings tile. "Try the demo" plays the pill demo with no AI; "Start talking" opens the assistant. Every step can be left for later;
 * Home shows what is missing.
 */
class OnboardingActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var steps: LinearLayout
    private lateinit var extras: LinearLayout
    private lateinit var demo: TextView
    private lateinit var tryIt: TextView
    private var api = "anthropic"
    private var modelOpen = false
    private var fields: List<EditText> = emptyList()
    private var status: TextView? = null
    private var statusText = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = SettingsStore(this)
        api = store.load().api
        modelOpen = savedInstanceState?.getBoolean("model") ?: (intent.getIntExtra("step", -1) == 3)
        val root = Kit.screen(this, null, back = store.welcomed)
        root.addView(hero(), Kit.lp(Kit.MATCH, dp(this, 120)))
        root.addView(Kit.display(this, "Set up Parachute"), Kit.lp(top = dp(this, 20), start = dp(this, 4)))
        root.addView(Kit.soft(this, "Three things it needs. Then just talk."), Kit.lp(top = dp(this, 2), start = dp(this, 4)))
        root.addView(Kit.label(this, "Needed"), Kit.lp(top = dp(this, 20), start = dp(this, 8), bottom = dp(this, 8)))
        steps = Kit.column(this)
        root.addView(steps)
        root.addView(Kit.label(this, "Shortcuts · optional"), Kit.lp(top = dp(this, 12), start = dp(this, 8), bottom = dp(this, 8)))
        extras = Kit.column(this)
        root.addView(extras)
        demo = Kit.filledButton(this, "Try the demo · no AI") { store.welcomed = true; PillDemo.play(this) }
        root.addView(Kit.row(this) {
            addView(Kit.tonalButton(context, "Run self-test") { finishFlow(SelfTestActivity::class.java) }, Kit.lp(0, Kit.WRAP, 1f, end = dp(context, 6)))
            addView(demo, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 6)))
        }, Kit.lp(top = dp(this, 16)))
        tryIt = Kit.textButton(this, "Later") { finishFlow(talk = ready()) }
        root.addView(tryIt, Kit.lp(top = dp(this, 4)))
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
        if (modelOpen) saveModel()
        super.onPause()
    }

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        store.welcomed = true
        @Suppress("DEPRECATION") super.onBackPressed()
    }

    private fun finishFlow(then: Class<out Activity>? = null, talk: Boolean = false) {
        if (modelOpen) saveModel()
        store.welcomed = true
        if (then != null) startActivity(Intent(this, then))
        if (talk) AssistantService.open(this, "welcome")
        finish()
    }

    private fun micOk() = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
    private fun accessOk() = PhoneUseAccessibilityService.instance != null
    private fun modelOk() = store.load().ready
    private fun ready() = micOk() && accessOk() && modelOk()

    /** The brand moment: a card of live Drift with the canopy in its calm middle. */
    private fun hero(): View = FrameLayout(this).apply {
        background = Kit.round(Kit.col(context, R.color.surface), dp(context, 28).toFloat())
        clipToOutline = true
        addView(Aurora(context).apply { intensity = 1f; speed = 0.4f }, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
        addView(Kit.icon(context, R.drawable.ic_parachute, R.color.on_surface, 48), FrameLayout.LayoutParams(dp(context, 48), dp(context, 48), Gravity.CENTER))
    }

    /** One step, a card of its own: round icon, title, one sentence, and a button that becomes "Done". */
    private fun step(icon: Int, title: String, sentence: String, done: Boolean, action: String, optional: Boolean = false, onClick: () -> Unit) {
        (if (optional) extras else steps).addView(Kit.row(this) {
            minimumHeight = dp(context, 68)
            background = Kit.round(Kit.col(context, R.color.surface), dp(context, 20).toFloat())
            setPadding(dp(context, 14), dp(context, 12), dp(context, 12), dp(context, 12))
            addView(Kit.badge(context, icon))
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
                addView(Kit.smallButton(context, action, onClick))
            }
        }, Kit.lp(bottom = dp(this, 8)))
    }

    private fun show() {
        // Keep what is typed in the model form across a redraw.
        if (modelOpen && fields.size == 3) saveModel()
        steps.removeAllViews()
        extras.removeAllViews()
        step(R.drawable.ic_l_mic, "Microphone", "So it can hear you, only while the pill is open", micOk(), "Allow") {
            if (!micOk()) requestPermissions(listOfNotNull(Manifest.permission.RECORD_AUDIO, if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null).toTypedArray(), 1)
        }
        step(R.drawable.ic_l_access, "Accessibility", "So it can read and tap the screen", accessOk(), "Open settings") {
            startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
        if (!accessOk()) steps.addView(Kit.soft(this, "Open “Parachute” in the list and turn it on. Greyed out? App info → ⋮ → Allow restricted settings.").apply { maxLines = 2 }, Kit.lp(start = dp(this, 16), end = dp(this, 16), bottom = dp(this, 12)))
        step(R.drawable.ic_l_model, "Model", "Your own key, called straight from this phone", modelOk(), if (modelOpen) "Close" else "Add") {
            if (modelOpen) saveModel()
            modelOpen = !modelOpen
            show()
        }
        if (modelOpen) modelForm()
        step(R.drawable.ic_l_assist, "Default assistant", "Hold the power button to talk", AssistService.held(this), "Set", optional = true) {
            startActivity(AssistService.settingsIntent())
        }
        if (Build.VERSION.SDK_INT >= 33) step(R.drawable.ic_l_toggle, "Quick Settings tile", "One tap in the shade to talk or stop", tileAdded, "Add", optional = true) { addTile() }
        Kit.enable(demo, accessOk())
        tryIt.text = if (ready()) "Start talking" else "Later"
    }

    private fun modelForm() {
        val s = store.load()
        val form = Kit.column(this) { background = Kit.round(Kit.col(context, R.color.surface), dp(context, 20).toFloat()); setPadding(dp(context, 16), dp(context, 6), dp(context, 16), dp(context, 16)) }
        form.addView(Kit.segmented(this, listOf("anthropic" to "Anthropic", "openai" to "OpenAI-compatible"), api) { api = it })
        val key = Kit.field(form, "API key", s.key, "required", secret = true, helper = "Stored encrypted on this phone (Android Keystore).")
        val model = Kit.field(form, "Model", s.model, "model id")
        val base = Kit.field(form, "Base URL (optional)", s.baseUrl, "the provider's own", helper = "For a gateway or a model on your own network.")
        fields = listOf(key, model, base)
        status = Kit.body(this, statusText).also { form.addView(it, Kit.lp(top = dp(this, 10))) }
        form.addView(Kit.row(this) {
            addView(Kit.tonalButton(context, "Test", R.drawable.ic_play) { testModel() })
            addView(Kit.textButton(context, "Save") { saveModel(); modelOpen = false; show() })
        }, Kit.lp(top = dp(this, 6)))
        steps.addView(form, Kit.lp(bottom = dp(this, 8)))
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        show()
    }

    private fun saveModel(): AppSettings {
        val (key, model, base) = fields.map { it.text.toString().trim() }.let { if (it.size == 3) it else return store.load() }
        return store.load().copy(api = api, key = key, model = model, baseUrl = base).also { store.save(it) }
    }

    private fun testModel() {
        val s = saveModel()
        fun say(text: String) { statusText = text; status?.text = text }
        if (!s.ready) { say("Enter the key and the model first."); return }
        say("Asking ${s.model}…")
        thread {
            val text = ModelTest.run(s)
            runOnUiThread { say(text); if (ModelTest.ok(text)) show() }
        }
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

/** One tiny model call through the Rust core, the same client a task uses. Blocking. */
object ModelTest {
    fun run(s: AppSettings): String {
        val request = JSONObject().put("op", "test_model").put("settings", s.forCore())
        val reply = runCatching { JSONObject(Core.nativeRun(AndroidHost.shared, request.toString())) }.getOrNull()
        return when {
            reply == null -> "The app's engine did not answer. Reinstall the app."
            reply.optBoolean("ok") -> "Works · %.1f s".format(java.util.Locale.US, reply.optLong("ms") / 1000.0)
            else -> why(reply.optString("error"))
        }
    }

    /** True for the line [run] returns when the model answered. */
    fun ok(line: String) = line.startsWith("Works")

    /** A provider's error as one plain sentence and what to do about it. */
    fun why(error: String): String {
        val e = error.lowercase()
        fun has(vararg words: String) = words.any { it in e }
        return when {
            // The core's own refusal of a public http:// host. Not "http://": every connection error names the URL.
            has("cleartext", "plain http") -> "Plain http:// works only for a host on your own network. Use https://."
            has("401", "403", "unauthorized", "authentication", "invalid api key", "invalid x-api-key", "permission") -> "The key was refused. Check the key."
            has("404", "not_found", "model not found", "does not exist", "unknown model") -> "The provider does not know this model. Check the model name."
            has("429", "rate limit", "quota", "credit", "billing") -> "The provider refused: too many requests or no credit. Check your plan."
            has("timed out", "timeout", "dns", "resolve", "connect", "unreachable", "refused", "network") -> "Could not reach the provider. Check the base URL and the connection."
            has("500", "502", "503", "529", "overloaded") -> "The provider has a problem right now. Try again in a minute."
            else -> "It did not work: " + error.take(140)
        }
    }
}
