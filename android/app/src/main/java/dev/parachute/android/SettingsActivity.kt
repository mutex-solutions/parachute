package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.widget.EditText
import android.widget.LinearLayout
import android.view.View
import android.widget.TextView
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.app.MicMeter
import dev.parachute.android.assist.AssistService
import kotlin.concurrent.thread

/**
 * Settings (LAB/design/spec.md §6.3). The first page is a short list; each row opens its own page of this same
 * activity (the "page" extra): Model, Checker and safety, Voice, Turn detection, Look, Calling Parachute.
 * Everything is saved when a page is left (and before a model test). Keys are shown as dots and stored sealed
 * ([SettingsStore]).
 */
class SettingsActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var s: AppSettings
    private lateinit var root: LinearLayout
    private var page = "root"
    /** Text fields of this page, by the setting they hold. */
    private val fields = HashMap<String, EditText>()
    private var status: TextView? = null
    private var statusRow: View? = null
    private var statusIcon: android.widget.ImageView? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = SettingsStore(this)
        page = intent.getStringExtra("page") ?: "root"
    }

    override fun onResume() {
        super.onResume()
        // Drawn again on every return, so a row's second line (model, assistant, tile) is always current.
        s = store.load()
        fields.clear()
        when (page) {
            "model" -> model()
            "checker" -> checker()
            "voice" -> voice()
            "turn" -> turn()
            "look" -> look()
            "calling" -> calling()
            else -> top()
        }
    }

    override fun onPause() {
        save()
        super.onPause()
    }

    private fun open(page: String) = startActivity(Intent(this, SettingsActivity::class.java).putExtra("page", page))

    private fun section(name: String, block: LinearLayout.() -> Unit) {
        root.addView(Kit.label(this, name), Kit.lp(top = dp(this, 20), start = dp(this, 16), bottom = dp(this, 8)))
        root.addView(Kit.group(this, block))
    }

    private fun top() {
        root = Kit.screen(this, "Settings")
        val speaks = if (s.speak) "speaks replies" else "silent replies"
        section("Agent") {
            addView(Kit.navRow(context, R.drawable.ic_l_model, "Model", if (s.ready) "${s.model} · ${if (s.api == "openai") "OpenAI-compatible" else "Anthropic"}" else "Not set yet") { open("model") })
            addView(Kit.navRow(context, R.drawable.ic_l_shield, "Checker and safety", if (s.jevKey.isNotEmpty()) "Jev checks the result first" else "The model checks its own result") { open("checker") })
            addView(Kit.switchRow(context, "Check the plan with me first", "Show a short plan and wait for “start”", s.planCheck, R.drawable.ic_l_lock) { s = s.copy(planCheck = it) })
        }
        section("Voice") {
            addView(Kit.navRow(context, R.drawable.ic_l_mic, "Voice", (if (s.elevenKey.isNotEmpty()) "ElevenLabs" else "The phone's own speech") + " · " + speaks) { open("voice") })
            addView(Kit.navRow(context, R.drawable.ic_l_wave, "Turn detection", "Ends after ${TurnPreset.of(s.turn).endSilenceMs} ms of silence") { open("turn") })
        }
        section("Look") {
            addView(Kit.navRow(context, R.drawable.ic_l_theme, "Look", "Theme: ${s.theme} · " + if (s.reduceMotion) "reduced motion" else "full motion") { open("look") })
        }
        section("Parachute") {
            addView(Kit.navRow(context, R.drawable.ic_l_assist, "Calling Parachute", if (AssistService.held(context)) "Assistant gesture, tile, app button" else "Tile and app button · assistant not set") { open("calling") })
            addView(Kit.navRow(context, R.drawable.ic_l_pulse, "Self-test", "Checks everything without AI") { startActivity(Intent(context, SelfTestActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_l_help, "Help", "What to say, how to open and stop Parachute") { startActivity(Intent(context, HelpActivity::class.java)) })
        }
        root.addView(Kit.soft(this, "Parachute ${runCatching { Core.nativeVersion().substringAfterLast(' ') }.getOrDefault("")} · open source, MIT OR Apache-2.0", 13f).apply { gravity = android.view.Gravity.CENTER }, Kit.lp(top = dp(this, 24)))
        Kit.enter(root)
    }

    private fun model() {
        root = Kit.screen(this, "Model")
        root.addView(Kit.label(this, "Where the thinking happens"), Kit.lp(start = dp(this, 16), bottom = dp(this, 8)))
        root.addView(Kit.segmented(this, listOf("anthropic" to "Anthropic", "openai" to "OpenAI-compatible"), s.api) { s = s.copy(api = it) })
        fields["baseUrl"] = Kit.field(root, "Base URL", s.baseUrl, "the provider's own", helper = "Optional. https://…, or http:// for a host on your own network.")
        fields["model"] = Kit.field(root, "Model", s.model, "model id")
        fields["key"] = Kit.field(root, "API key", s.key, "your key", secret = true, helper = "Stored encrypted on this phone (Android Keystore). Parachute calls the model straight from this phone.")
        root.addView(Kit.tonalButton(this, "Test connection") { test() }.apply {
            minHeight = dp(context, 40)
            background = Kit.pressable(context, Kit.col(context, R.color.primary_container), 20)
            setTextColor(Kit.col(context, R.color.on_primary_container))
        }, Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(this, 16)))
        // The result row: green "Works · 0.8 s", or red with the plain reason and what to do.
        statusIcon = Kit.icon(this, R.drawable.ic_l_ok, R.color.ok, 20)
        status = Kit.text(this, "", 14f, R.color.on_surface)
        statusRow = Kit.row(this) {
            visibility = View.GONE
            minimumHeight = dp(context, 48)
            setPadding(dp(context, 14), dp(context, 10), dp(context, 14), dp(context, 10))
            addView(statusIcon, Kit.lp(dp(context, 20), dp(context, 20)))
            addView(status, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 12)))
        }
        root.addView(statusRow, Kit.lp(top = dp(this, 12)))
        root.addView(Kit.group(this) {
            addView(Kit.switchRow(context, "Check the plan with me first", "Show a short plan and wait for “start”", s.planCheck, R.drawable.ic_l_lock) { s = s.copy(planCheck = it) })
        }, Kit.lp(top = dp(this, 12)))
        Kit.enter(root)
    }

    private fun checker() {
        root = Kit.screen(this, "Checker and safety")
        root.addView(Kit.label(this, "Checker"), Kit.lp(start = dp(this, 16)))
        root.addView(Kit.soft(this, "After the work, a second look decides whether the task is really done."), Kit.lp(top = dp(this, 4), start = dp(this, 16), end = dp(this, 16)))
        fields["checkModel"] = Kit.field(root, "Checker model", s.checkModel, "same as the model", helper = "Optional. A faster model for the final check.")
        fields["jevKey"] = Kit.field(root, "TypeSafe Jev key", s.jevKey, "none", secret = true, helper = "Optional. With a key, Jev checks first.")
        section("Always asks me before") {
            for (what in listOf("Sending messages and email", "Paying or buying", "Deleting", "Posting in public", "Calling and installing")) {
                addView(Kit.line(context, R.drawable.ic_l_ok, what))
            }
        }
        section("If I do not answer") {
            addView(Kit.line(context, R.drawable.ic_l_minus, "It does not do it", "The question on the pill waits for your tap or your voice. No answer means no."))
            addView(Kit.line(context, R.drawable.ic_l_stopc, "Stop", "The red button on the pill, Stop in the notification, or the tile. Back does not stop: it belongs to the app underneath."))
        }
        Kit.enter(root)
    }

    private fun voice() {
        root = Kit.screen(this, "Voice")
        section("Speaking") {
            addView(Kit.switchRow(context, "Speak replies", "Says “On it” and the result out loud", s.speak, R.drawable.ic_l_speaker) { s = s.copy(speak = it) })
        }
        root.addView(Kit.label(this, "Better voices"), Kit.lp(top = dp(this, 20), start = dp(this, 16)))
        fields["elevenKey"] = Kit.field(root, "ElevenLabs key", s.elevenKey, "none: the phone's own speech", secret = true, helper = "Optional. Scribe listens and Flash speaks instead of the phone's engines.")
        section("Microphone") {
            addView(Kit.pad(context) {
                addView(Kit.text(context, "Microphone now", 16f))
                addView(MicMeter(context), Kit.lp(top = dp(context, 12)))
            })
        }
        Kit.enter(root)
    }

    private fun turn() {
        root = Kit.screen(this, "Turn detection")
        root.addView(Kit.label(this, "When you have finished talking"), Kit.lp(start = dp(this, 16), bottom = dp(this, 8)))
        val hint = Kit.text(this, turnTitle(s.turn), 16f)
        val more = Kit.soft(this, turnHint(s.turn))
        root.addView(Kit.segmented(this, TurnPreset.values().map { it.id to it.label }, s.turn) { s = s.copy(turn = it); hint.text = turnTitle(it); more.text = turnHint(it) })
        root.addView(Kit.group(this) {
            addView(Kit.pad(context) { addView(hint); addView(more, Kit.lp(top = dp(context, 2))) })
            addView(Kit.switchRow(context, "Let me interrupt while it speaks", "Talking while Parachute speaks stops its speech", s.bargeIn, R.drawable.ic_l_mic) { s = s.copy(bargeIn = it) })
        }, Kit.lp(top = dp(this, 12)))
        section("Session") {
            addView(Kit.switchRow(context, "Stay open until I close it", "After a task it listens for the next request, with no tap. The microphone stays on while the pill is visible.", s.keepListening, R.drawable.ic_l_mic) { s = s.copy(keepListening = it) })
            addView(Kit.pad(context) {
                addView(Kit.text(context, "Microphone now", 16f))
                addView(MicMeter(context), Kit.lp(top = dp(context, 12)))
            })
        }
        Kit.enter(root)
    }

    private fun look() {
        root = Kit.screen(this, "Look")
        root.addView(Kit.label(this, "Theme"), Kit.lp(start = dp(this, 16), bottom = dp(this, 8)))
        root.addView(Kit.segmented(this, listOf("system" to "System", "light" to "Light", "dark" to "Dark"), s.theme) {
            s = s.copy(theme = it)
            save()
            Kit.applyTheme(this, it)
        })
        root.addView(Kit.group(this) {
            addView(Kit.line(context, R.drawable.ic_l_theme, "Colours follow your wallpaper", "Material You · Android 12 and later"))
            addView(Kit.switchRow(context, "Reduce motion", "A still gradient in the app · the pill follows the phone's “Remove animations”", s.reduceMotion, R.drawable.ic_l_pulse) { s = s.copy(reduceMotion = it) })
        }, Kit.lp(top = dp(this, 12)))
        Kit.enter(root)
    }

    private fun calling() {
        root = Kit.screen(this, "Calling Parachute")
        val held = AssistService.held(this)
        val tile = getSharedPreferences("app", MODE_PRIVATE).getBoolean("tile_added", false)
        val access = com.phoneuse.service.PhoneUseAccessibilityService.instance != null
        root.addView(Kit.group(this) {
            addView(Kit.navRow(context, R.drawable.ic_l_assist, "Digital assistant", if (held) "Parachute is the phone's assistant · hold power or swipe from a corner" else "Another assistant is set · tap to choose Parachute") { startActivity(AssistService.settingsIntent()) })
            addView(Kit.navRow(context, R.drawable.ic_l_toggle, "Quick Settings tile", if (tile) "Added · one tap to talk, one tap to stop" else "Not added yet · tap to add it") { startActivity(Intent(context, OnboardingActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_l_access, "Accessibility service", if (access) "On · needed to read and tap the screen" else "Off · Parachute cannot read or tap the screen") { startActivity(Intent(android.provider.Settings.ACTION_ACCESSIBILITY_SETTINGS)) })
            addView(Kit.line(context, R.drawable.ic_l_bell, "Notification", "Shows what it is doing, with Stop"))
        })
        section("On this phone") {
            addView(Kit.line(context, R.drawable.ic_l_info, "${Build.MODEL} · Android ${Build.VERSION.RELEASE}", "Hold the power button for half a second. If another assistant opens instead, choose Parachute under Default apps."))
            addView(Kit.navRow(context, R.drawable.ic_l_phone, "Setup", "Go through the welcome steps again") { startActivity(Intent(context, OnboardingActivity::class.java)) })
        }
        Kit.enter(root)
    }

    private fun turnTitle(id: String) = "End of turn after ${TurnPreset.of(id).endSilenceMs} ms of silence"

    private fun turnHint(id: String) = when (TurnPreset.of(id)) {
        TurnPreset.PATIENT -> "Patient: good if you pause to think."
        TurnPreset.NORMAL -> "Normal: right for most people."
        TurnPreset.FAST -> "Fast: quick, but may cut in on a pause."
    }

    private fun save(): AppSettings {
        // Other pages and the welcome steps may have changed other settings: take theirs, keep this page's own.
        val disk = store.load()
        fun text(name: String, old: String) = fields[name]?.text?.toString()?.trim() ?: old
        s = when (page) {
            "model" -> disk.copy(api = s.api, baseUrl = text("baseUrl", disk.baseUrl), key = text("key", disk.key), model = text("model", disk.model), planCheck = s.planCheck)
            "checker" -> disk.copy(checkModel = text("checkModel", disk.checkModel), jevKey = text("jevKey", disk.jevKey))
            "voice" -> disk.copy(speak = s.speak, elevenKey = text("elevenKey", disk.elevenKey))
            "turn" -> disk.copy(turn = s.turn, bargeIn = s.bargeIn, keepListening = s.keepListening)
            "look" -> disk.copy(theme = s.theme, reduceMotion = s.reduceMotion)
            "root" -> disk.copy(planCheck = s.planCheck)
            else -> disk
        }
        store.save(s)
        return s
    }

    private fun test() {
        val now = save()
        val line = status ?: return
        fun show(text: String, tone: Int, icon: Int) {
            line.text = text
            statusRow?.visibility = View.VISIBLE
            statusRow?.background = Kit.round(Kit.alpha(Kit.col(this, tone), 0.14f), dp(this, 16).toFloat())
            statusIcon?.setImageResource(icon)
            statusIcon?.imageTintList = android.content.res.ColorStateList.valueOf(Kit.col(this, tone))
        }
        if (!now.ready) { show("Enter the key and the model first.", R.color.warn, R.drawable.ic_l_alert); return }
        show("Asking ${now.model}…", R.color.on_surface_variant, R.drawable.ic_l_pulse)
        thread {
            val text = ModelTest.run(now)
            runOnUiThread { if (ModelTest.ok(text)) show(text, R.color.ok, R.drawable.ic_l_ok) else show(text, R.color.bad, R.drawable.ic_l_fail) }
        }
    }
}
