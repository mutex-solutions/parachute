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
import android.view.WindowInsets
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Aurora
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.assist.AssistService
import dev.parachute.android.assist.ParachuteTile
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * The welcome steps: what Parachute is, then the four things it needs (accessibility, a model, the microphone,
 * the assistant role), one per page. Each page shows whether its step is done and moves on by itself when the
 * user comes back from the system screen with it done. Every step can be skipped and finished later from Home.
 */
class OnboardingActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var page: LinearLayout
    private lateinit var dots: LinearLayout
    private lateinit var primary: TextView
    private lateinit var secondary: TextView
    private var step = 0
    private var api = "anthropic"
    private var fields: List<EditText> = emptyList()
    private var status: TextView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = SettingsStore(this)
        api = store.load().api
        step = savedInstanceState?.getInt("step") ?: intent.getIntExtra("step", -1).takeIf { it in 0..LAST } ?: firstOpen()
        window.setDecorFitsSystemWindows(false)
        page = Kit.column(this) { setPadding(dp(context, 28), dp(context, 8), dp(context, 28), dp(context, 16)) }
        dots = Kit.row(this) { gravity = Gravity.CENTER }
        primary = Kit.filledButton(this, "") { onPrimary() }
        secondary = Kit.textButton(this, "") { next() }
        val bottom = Kit.column(this) {
            setPadding(dp(context, 24), dp(context, 8), dp(context, 24), dp(context, 16))
            addView(primary)
            addView(secondary, Kit.lp(top = dp(context, 4)))
        }
        val root = Kit.column(this) {
            addView(dots, Kit.lp(Kit.MATCH, dp(context, 40)))
            addView(ScrollView(context).apply { isVerticalScrollBarEnabled = false; addView(page) }, Kit.lp(Kit.MATCH, 0, 1f))
            addView(bottom)
        }
        root.setOnApplyWindowInsetsListener { v, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }
        setContentView(root)
        show()
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putInt("step", step)
    }

    /** Coming back from a system screen: if the step got done there, go on. */
    override fun onResume() {
        super.onResume()
        page.postDelayed({ if (!isDestroyed) { if (done(step) && step in 1..4 && cameBack) next() else show() }; cameBack = false }, 600)
    }

    private var cameBack = false

    @Deprecated("Deprecated in Java")
    override fun onBackPressed() {
        if (step > 0) { step--; show() } else { store.welcomed = true; @Suppress("DEPRECATION") super.onBackPressed() }
    }

    /** The first page that still has something to do (0 on the very first start). */
    private fun firstOpen(): Int = if (!store.welcomed) 0 else (1..4).firstOrNull { !done(it) } ?: 5

    private fun done(i: Int): Boolean = when (i) {
        1 -> PhoneUseAccessibilityService.instance != null
        2 -> store.load().ready
        3 -> checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        4 -> AssistService.held(this)
        else -> true
    }

    private fun next() {
        if (step == 2) saveModel()
        if (step >= LAST) { finishFlow(null); return }
        step++
        show()
    }

    private fun finishFlow(then: Class<out Activity>?) {
        store.welcomed = true
        if (then != null) startActivity(Intent(this, then))
        finish()
    }

    private fun hero(icon: Int, ok: Boolean): View = FrameLayout(this).apply {
        val size = dp(context, 168)
        background = Kit.round(Kit.col(context, R.color.surface), size.toFloat())
        clipToOutline = true
        addView(Aurora(context).apply { intensity = 0.95f; speed = 0.35f }, FrameLayout.LayoutParams(Kit.MATCH, Kit.MATCH))
        addView(Kit.badge(context, icon, 76, R.color.bg, R.color.on_surface), FrameLayout.LayoutParams(dp(context, 76), dp(context, 76), Gravity.CENTER))
        layoutParams = Kit.lp(size, size, top = dp(context, 20), bottom = dp(context, 28), gravity = Gravity.CENTER_HORIZONTAL)
    }

    private fun chip(text: String, ok: Boolean) = Kit.text(this, (if (ok) "✓  " else "") + text, 13f, if (ok) R.color.ok else R.color.on_surface_variant, medium = true).apply {
        background = Kit.round(Kit.alpha(Kit.col(context, if (ok) R.color.ok else R.color.on_surface), 0.12f), dp(context, 16).toFloat())
        setPadding(dp(context, 12), dp(context, 6), dp(context, 12), dp(context, 6))
        layoutParams = Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(context, 16))
    }

    private fun bullet(parent: LinearLayout, icon: Int, text: String) = parent.addView(Kit.row(this) {
        gravity = Gravity.TOP
        addView(Kit.icon(context, icon, R.color.primary, 20), Kit.lp(dp(context, 20), dp(context, 20), top = dp(context, 1)))
        addView(Kit.body(context, text), Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 12)))
    }, Kit.lp(top = dp(this, 12)))

    private fun show() {
        page.removeAllViews()
        dots.removeAllViews()
        for (i in 0..LAST) dots.addView(View(this).apply {
            background = Kit.round(Kit.col(context, if (i == step) R.color.primary else R.color.outline), dp(context, 4).toFloat())
        }, Kit.lp(dp(this, if (i == step) 24 else 8), dp(this, 8), start = dp(this, 3), end = dp(this, 3)))
        val ok = done(step)
        fields = emptyList()
        status = null
        secondary.visibility = View.VISIBLE
        when (step) {
            0 -> {
                page.addView(hero(R.drawable.ic_parachute, false))
                page.addView(Kit.display(this, "Say it.\nParachute does it."))
                page.addView(Kit.body(this, "Parachute is an open voice assistant that works your phone for you: it opens apps, taps, types, and checks its own work. It uses the model you choose, with your own key.").apply { textSize = 16f }, Kit.lp(top = dp(this, 12)))
                bullet(page, R.drawable.ic_mic, "One press opens it over any app. It stays on top and keeps listening until you close it.")
                bullet(page, R.drawable.ic_stop, "A glowing screen edge shows when it is in charge. Stop is always one tap away.")
                bullet(page, R.drawable.ic_check_circle, "It asks before anything risky, like sending or paying.")
                primary.text = "Get started"
                secondary.visibility = View.INVISIBLE
            }
            1 -> {
                page.addView(hero(R.drawable.ic_accessibility, ok))
                page.addView(Kit.headline(this, "Let Parachute see and tap"))
                page.addView(Kit.body(this, "Parachute uses Android's accessibility service to read what is on the screen and to tap and type for you. It does this only while it works on a task you asked for.").apply { textSize = 16f }, Kit.lp(top = dp(this, 10)))
                bullet(page, R.drawable.ic_chevron, "In the next screen, open “Parachute” and turn it on.")
                bullet(page, R.drawable.ic_chevron, "What it reads goes only to the model you set up, never to us.")
                page.addView(chip(if (ok) "Accessibility is on" else "Not turned on yet", ok))
                primary.text = if (ok) "Continue" else "Open accessibility settings"
            }
            2 -> {
                page.addView(Kit.headline(this, "Bring your model"), Kit.lp(top = dp(this, 12)))
                page.addView(Kit.body(this, "Parachute talks to the model directly from this phone. Pick the API, paste a key and name the model.").apply { textSize = 16f }, Kit.lp(top = dp(this, 10)))
                val s = store.load()
                page.addView(Kit.segmented(this, listOf("anthropic" to "Anthropic", "openai" to "OpenAI-compatible"), api) { api = it }, Kit.lp(top = dp(this, 18)))
                val key = Kit.field(page, "API key", s.key, "required", secret = true, helper = "Stored encrypted on this phone (Android Keystore).")
                val model = Kit.field(page, "Model", s.model, "model id")
                val base = Kit.field(page, "Base URL (optional)", s.baseUrl, "the provider's own", helper = "For a gateway or a model on your own network.")
                fields = listOf(key, model, base)
                status = Kit.body(this, "").also { page.addView(it, Kit.lp(top = dp(this, 12))) }
                page.addView(Kit.tonalButton(this, "Test the model", R.drawable.ic_play) { testModel() }, Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(this, 8)))
                primary.text = "Save and continue"
            }
            3 -> {
                page.addView(hero(R.drawable.ic_mic, ok))
                page.addView(Kit.headline(this, "Talk to it"))
                page.addView(Kit.body(this, "Parachute listens only while it is open: the pill on top of the screen and a notification show it. Close the pill and the microphone is off.").apply { textSize = 16f }, Kit.lp(top = dp(this, 10)))
                bullet(page, R.drawable.ic_volume, "It answers out loud. Start talking and it stops to listen.")
                page.addView(chip(if (ok) "Microphone allowed" else "Not allowed yet", ok))
                primary.text = if (ok) "Continue" else "Allow the microphone"
            }
            4 -> {
                page.addView(hero(R.drawable.ic_assistant, ok))
                page.addView(Kit.headline(this, "Make it your assistant"))
                page.addView(Kit.body(this, "As the phone's digital assistant, Parachute opens from anywhere: long-press the power button, or swipe up from a bottom corner.").apply { textSize = 16f }, Kit.lp(top = dp(this, 10)))
                bullet(page, R.drawable.ic_chevron, "In the next screen: Digital assistant app → Parachute.")
                bullet(page, R.drawable.ic_chevron, "You can also add the Parachute tile to Quick Settings.")
                page.addView(chip(if (ok) "Parachute is your assistant" else "Another assistant is set", ok))
                if (Build.VERSION.SDK_INT >= 33) page.addView(Kit.tonalButton(this, "Add the Quick Settings tile") { addTile() }, Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(this, 16)))
                primary.text = if (ok) "Continue" else "Choose the assistant"
            }
            else -> {
                val missing = (1..3).filter { !done(it) }
                page.addView(hero(R.drawable.ic_parachute, missing.isEmpty()))
                page.addView(Kit.display(this, if (missing.isEmpty()) "You're set." else "Almost there."))
                page.addView(Kit.body(this, if (missing.isEmpty()) "Run the self-test to see the microphone, the voice and the screen control work, with no AI involved. Or just start talking."
                else "Some steps were skipped. Parachute's home screen shows what is left.").apply { textSize = 16f }, Kit.lp(top = dp(this, 12)))
                primary.text = "Run the self-test"
                secondary.text = "Go to Parachute"
            }
        }
        if (step in 1..4) secondary.text = if (ok) "" else "Skip for now"
        if (step in 1..4 && ok) secondary.visibility = View.INVISIBLE
        Kit.enter(page)
    }

    private fun onPrimary() {
        val ok = done(step)
        when (step) {
            1 -> if (ok) next() else { cameBack = true; startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
            2 -> next()
            3 -> if (ok) next() else requestPermissions(listOfNotNull(Manifest.permission.RECORD_AUDIO, if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null).toTypedArray(), 1)
            4 -> if (ok) next() else { cameBack = true; startActivity(AssistService.settingsIntent()) }
            LAST -> finishFlow(SelfTestActivity::class.java)
            else -> next()
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (done(3)) next() else show()
    }

    private fun saveModel(): AppSettings {
        val (key, model, base) = fields.map { it.text.toString().trim() }.let { if (it.size == 3) it else return store.load() }
        return store.load().copy(api = api, key = key, model = model, baseUrl = base).also { store.save(it) }
    }

    private fun testModel() {
        val s = saveModel()
        val out = status ?: return
        if (!s.ready) { out.text = "Enter the key and the model first."; return }
        out.text = "Asking ${s.model}…"
        thread {
            val text = ModelTest.run(s)
            runOnUiThread { if (status === out) out.text = text }
        }
    }

    private fun addTile() {
        if (Build.VERSION.SDK_INT < 33) return
        runCatching {
            getSystemService(StatusBarManager::class.java).requestAddTileService(
                ComponentName(this, ParachuteTile::class.java), "Parachute", Icon.createWithResource(this, R.drawable.ic_parachute), mainExecutor,
            ) { }
        }
    }

    private companion object {
        const val LAST = 5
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
