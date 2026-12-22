package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.assist.AssistService
import kotlin.concurrent.thread

/**
 * Settings (LAB/design/spec.md §6.3): model (with plan-check), checker, voice and turn detection, safety, look,
 * calling Parachute, self-test and help.
 * Everything is saved when the screen is left (and before a model test). Keys are shown as dots and stored sealed
 * ([SettingsStore]).
 */
class SettingsActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var s: AppSettings
    private lateinit var baseUrl: EditText
    private lateinit var key: EditText
    private lateinit var model: EditText
    private lateinit var checkModel: EditText
    private lateinit var jevKey: EditText
    private lateinit var elevenKey: EditText
    private lateinit var status: TextView
    private lateinit var assistant: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = SettingsStore(this)
        s = store.load()
        val root = Kit.screen(this, "Settings")

        section(root, "MODEL") {
            addView(Kit.body(context, "Parachute calls the model straight from this phone, with your key."))
            addView(Kit.segmented(context, listOf("anthropic" to "Anthropic", "openai" to "OpenAI-compatible"), s.api) { s = s.copy(api = it) }, Kit.lp(top = dp(context, 14)))
            key = Kit.field(this, "API key", s.key, "required", secret = true)
            model = Kit.field(this, "Model", s.model, "model id, required")
            baseUrl = Kit.field(this, "Base URL", s.baseUrl, "the provider's own", helper = "Optional. https://…, or http:// for a host on your own network.")
            status = Kit.body(context, "").apply { setTextIsSelectable(true) }
            addView(status, Kit.lp(top = dp(context, 12)))
            addView(Kit.tonalButton(context, "Test the model", R.drawable.ic_play) { test() }, Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(context, 6)))
            addView(Kit.divider(context))
            addView(Kit.switchRow(context, "Check the plan with me first", "Parachute says its plan in a sentence and waits for your yes.", s.planCheck) { s = s.copy(planCheck = it) })
        }
        section(root, "CHECKER") {
            addView(Kit.body(context, "After the work, a second look decides whether the task is really done."))
            checkModel = Kit.field(this, "Checker model", s.checkModel, "same as the model", helper = "Optional. A faster model for the final check.")
            jevKey = Kit.field(this, "TypeSafe Jev key", s.jevKey, "none", secret = true, helper = "Optional. With a key, Jev checks first.")
        }
        section(root, "VOICE") {
            addView(Kit.switchRow(context, "Speak answers", "Says “On it” and the result out loud.", s.speak) { s = s.copy(speak = it) })
            addView(Kit.switchRow(context, "Keep listening", "After a task, listen for the next request without a tap.", s.keepListening) { s = s.copy(keepListening = it) })
            addView(Kit.switchRow(context, "Barge-in", "Talking while Parachute speaks stops its speech.", s.bargeIn) { s = s.copy(bargeIn = it) })
            addView(Kit.divider(context))
            addView(Kit.text(context, "Turn detection", 15f, medium = true))
            val hint = Kit.body(context, turnHint(s.turn))
            addView(Kit.segmented(context, TurnPreset.values().map { it.id to it.label }, s.turn) { s = s.copy(turn = it); hint.text = turnHint(it) }, Kit.lp(top = dp(context, 10)))
            addView(hint, Kit.lp(top = dp(context, 8)))
            addView(Kit.divider(context))
            addView(Kit.text(context, "Microphone", 15f, medium = true))
            addView(dev.parachute.android.app.MicMeter(context), Kit.lp(top = dp(context, 10)))
            elevenKey = Kit.field(this, "ElevenLabs key", s.elevenKey, "none: the phone's own speech", secret = true, helper = "Optional. Scribe listens and Flash speaks instead of the phone's engines.")
        }
        section(root, "SAFETY") {
            addView(Kit.text(context, "Always asks first", 15f, medium = true))
            addView(Kit.text(context, "Sending, posting, paying, buying, deleting, calling and installing wait for your Allow on the pill. No answer means no.", 13f, R.color.on_surface_variant), Kit.lp(top = dp(context, 4)))
            addView(Kit.divider(context))
            addView(Kit.text(context, "Stop", 15f, medium = true))
            addView(Kit.text(context, "The red button on the pill, Stop in the notification, or the tile. Back does not stop: it belongs to the app underneath.", 13f, R.color.on_surface_variant), Kit.lp(top = dp(context, 4)))
        }
        section(root, "LOOK") {
            addView(Kit.text(context, "Theme", 15f, medium = true))
            addView(Kit.segmented(context, listOf("system" to "System", "light" to "Light", "dark" to "Dark"), s.theme) {
                s = s.copy(theme = it)
                save()
                Kit.applyTheme(context, it)
            }, Kit.lp(top = dp(context, 10)))
            addView(Kit.body(context, "Colours follow your wallpaper (Material You) on Android 12 and later."), Kit.lp(top = dp(context, 8)))
            addView(Kit.switchRow(context, "Reduce motion", "A still gradient and a steady glow. Also follows the phone's “Remove animations”.", s.reduceMotion) { s = s.copy(reduceMotion = it) }, Kit.lp(top = dp(context, 8)))
        }
        assistant = Kit.body(this, "")
        section(root, "CALLING PARACHUTE", pad = 8) {
            addView(Kit.navRow(context, R.drawable.ic_assistant, "Digital assistant", "Long-press power or swipe from a corner to open Parachute.") { startActivity(AssistService.settingsIntent()) })
            addView(assistant, Kit.lp(start = dp(context, 72), bottom = dp(context, 8)))
            addView(Kit.navRow(context, R.drawable.ic_accessibility, "Accessibility service", "Needed to see and tap. Turn it off to take all access away.") { startActivity(Intent(android.provider.Settings.ACTION_ACCESSIBILITY_SETTINGS)) })
            addView(Kit.navRow(context, R.drawable.ic_parachute_small, "Quick Settings tile", "One tap in the shade opens or closes Parachute. Add it from the setup screen.") { startActivity(Intent(context, OnboardingActivity::class.java)) })
        }
        section(root, "SELF-TEST AND HELP", pad = 8) {
            addView(Kit.navRow(context, R.drawable.ic_check_circle, "Self-test", "Check everything without any AI.") { startActivity(Intent(context, SelfTestActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_help, "Help", "What to say, how to open and stop Parachute.") { startActivity(Intent(context, HelpActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_parachute, "Setup", "Go through the welcome steps again.") { startActivity(Intent(context, OnboardingActivity::class.java)) })
        }
        root.addView(Kit.body(this, "Parachute ${runCatching { Core.nativeVersion().substringAfterLast(' ') }.getOrDefault("")} · open source, MIT OR Apache-2.0").apply { gravity = android.view.Gravity.CENTER }, Kit.lp(top = dp(this, 20)))
        Kit.enter(root)
    }

    private fun section(root: LinearLayout, name: String, pad: Int = 20, block: LinearLayout.() -> Unit) {
        root.addView(Kit.label(this, name), Kit.lp(top = dp(this, 20), start = dp(this, 20), bottom = dp(this, 8)))
        root.addView(Kit.card(this, padDp = pad, block = block))
    }

    private fun turnHint(id: String) = when (TurnPreset.of(id)) {
        TurnPreset.PATIENT -> "Patient: waits about 1.5 s of silence. Good if you pause to think."
        TurnPreset.NORMAL -> "Normal: waits about 0.7 s of silence."
        TurnPreset.FAST -> "Fast: starts after about 0.45 s. May cut in on a pause."
    }

    override fun onResume() {
        super.onResume()
        assistant.text = if (AssistService.held(this)) "✓ Parachute is the phone's assistant." else "Another assistant is set. Tap to choose Parachute."
    }

    override fun onPause() {
        save()
        super.onPause()
    }

    private fun save(): AppSettings {
        // Other fields may have changed since this screen read them (the welcome steps): keep ours, field by field.
        s = s.copy(
            baseUrl = baseUrl.text.toString().trim(), key = key.text.toString().trim(), model = model.text.toString().trim(),
            checkModel = checkModel.text.toString().trim(), jevKey = jevKey.text.toString().trim(), elevenKey = elevenKey.text.toString().trim(),
        )
        store.save(s)
        return s
    }

    private fun test() {
        val now = save()
        if (!now.ready) { status.text = "Enter the key and the model first."; return }
        status.text = "Asking ${now.model}…"
        thread {
            val text = ModelTest.run(now)
            runOnUiThread { status.text = text }
        }
    }
}
