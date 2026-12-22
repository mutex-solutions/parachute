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
        root.addView(hero(), Kit.lp(Kit.MATCH, dp(this, 240)))
        root.addView(Kit.label(this, "NEEDED"), Kit.lp(top = dp(this, 20), start = dp(this, 12), bottom = dp(this, 8)))
        steps = Kit.card(this, padDp = 8)
        root.addView(steps)
        root.addView(Kit.label(this, "SHORTCUTS  ·  OPTIONAL"), Kit.lp(top = dp(this, 20), start = dp(this, 12), bottom = dp(this, 8)))
        extras = Kit.card(this, padDp = 8)
        root.addView(extras)
        demo = Kit.filledButton(this, "Try the demo · no AI") { store.welcomed = true; PillDemo.play(this) }
        root.addView(Kit.row(this) {
            addView(Kit.tonalButton(context, "Run self-test") { finishFlow(SelfTestActivity::class.java) }, Kit.lp(0, Kit.WRAP, 1f, end = dp(context, 6)))
            addView(demo, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 6)))
        }, Kit.lp(top = dp(this, 24)))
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

    /** The brand moment: live smoke, the canopy, and what this screen is for. */
    private fun hero(): View = FrameLayout(this).apply {
        background = Kit.round(Kit.col(context, R.color.surface), dp(context, 32).toFloat())
        clipToOutline = true
        addView(Aurora(context).apply { intensity = 1f; speed = 0.4f }, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
        addView(View(context).apply { setBackgroundColor(Kit.alpha(Kit.col(context, R.color.surface), 0.18f)) }, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
        addView(Kit.column(context) {
            addView(Kit.badge(context, R.drawable.ic_parachute, 56, R.color.on_surface, R.color.bg))
            addView(Kit.text(context, "Set up Parachute", 26f), Kit.lp(top = dp(context, 18)))
            addView(Kit.text(context, "Three things it needs. Then just talk.", 15f, R.color.on_surface), Kit.lp(top = dp(context, 4)))
        }, FrameLayout.LayoutParams(Kit.MATCH, Kit.WRAP, Gravity.BOTTOM).apply { setMargins(dp(context, 24), 0, dp(context, 24), dp(context, 24)) })
    }

    /** One step: icon, title, one sentence, and a button that becomes "Done ✓". */
    private fun step(icon: Int, title: String, sentence: String, done: Boolean, action: String, optional: Boolean = false, onClick: () -> Unit) {
        (if (optional) extras else steps).addView(Kit.row(this) {
            minimumHeight = dp(context, 76)
            setPadding(dp(context, 12), dp(context, 12), dp(context, 12), dp(context, 12))
            addView(Kit.badge(context, icon))
            addView(Kit.column(context) {
                addView(Kit.text(context, title, 15f, medium = true))
                addView(Kit.text(context, sentence, 13f, R.color.on_surface_variant), Kit.lp(top = dp(context, 2)))
            }, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 14), end = dp(context, 10)))
            if (done) {
                addView(Kit.text(context, "Done ✓", 14f, R.color.ok, medium = true).apply {
                    gravity = Gravity.CENTER
                    minHeight = dp(context, 40)
                    setPadding(dp(context, 12), 0, dp(context, 12), 0)
                    background = Kit.round(Kit.alpha(Kit.col(context, R.color.ok), 0.12f), dp(context, 20).toFloat())
                    setOnClickListener { onClick() }
                })
            } else {
                addView(Kit.smallButton(context, action, onClick))
            }
        })
    }

    private fun show() {
        // Keep what is typed in the model form across a redraw.
        if (modelOpen && fields.size == 3) saveModel()
        steps.removeAllViews()
        extras.removeAllViews()
        step(R.drawable.ic_mic, "Microphone", "So you can talk to it. It listens only while the pill is open.", micOk(), "Allow") {
            if (!micOk()) requestPermissions(listOfNotNull(Manifest.permission.RECORD_AUDIO, if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null).toTypedArray(), 1)
        }
        step(R.drawable.ic_accessibility, "Accessibility", "So it can tap and read the screen, only for a task you asked for.", accessOk(), "Turn on") {
            startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
        }
        if (!accessOk()) steps.addView(Kit.text(this, "In the list, open “Parachute” and turn it on. If the switch is greyed out (the app was installed from a file): App info → ⋮ → Allow restricted settings.", 12.5f, R.color.on_surface_variant), Kit.lp(start = dp(this, 66), end = dp(this, 16), bottom = dp(this, 8)))
        step(R.drawable.ic_key, "Model and key", "Your own model, called straight from this phone.", modelOk(), if (modelOpen) "Close" else "Set up") {
            if (modelOpen) saveModel()
            modelOpen = !modelOpen
            show()
        }
        if (modelOpen) modelForm()
        step(R.drawable.ic_assistant, "Digital assistant", "Hold the power button, or swipe from a bottom corner, to open it anywhere.", AssistService.held(this), "Choose", optional = true) {
            startActivity(AssistService.settingsIntent())
        }
        if (Build.VERSION.SDK_INT >= 33) step(R.drawable.ic_parachute_small, "Quick Settings tile", "One tap in the shade opens or closes Parachute.", tileAdded, "Add", optional = true) { addTile() }
        Kit.enable(demo, accessOk())
        tryIt.text = if (ready()) "Start talking" else "Later"
    }

    private fun modelForm() {
        val s = store.load()
        val form = Kit.column(this) { setPadding(dp(context, 12), 0, dp(context, 12), dp(context, 12)) }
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
        steps.addView(form)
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
            runOnUiThread { say(text); if (text.startsWith("Works")) show() }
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
            reply == null -> "The core failed."
            reply.optBoolean("ok") -> "Works: ${s.model} answered in ${reply.optLong("ms")} ms."
            else -> "Failed: ${reply.optString("error")}"
        }
    }
}
