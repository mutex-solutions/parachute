package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.widget.EditText
import android.widget.LinearLayout
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.app.MicMeter
import dev.parachute.android.app.SetupForm
import dev.parachute.android.assist.AssistService

/**
 * Settings (LAB/design/spec.md §6.3). The first page is the setup form ([SetupForm], the same as on the welcome
 * screen) and, below it, a short list; each row opens its own page of this same activity (the "page" extra):
 * Safety, Listening, Look, Ways to open it. Everything is saved when a page is left (and before a test). Keys are shown as dots and stored sealed
 * ([SettingsStore]).
 */
class SettingsActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var s: AppSettings
    private lateinit var root: LinearLayout
    private var page = "root"
    /** Text fields of this page, by the setting they hold. */
    private val fields = HashMap<String, EditText>()
    /** The setup form of the first page. */
    private var form: SetupForm? = null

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
        form?.dispose()
        form = null
        when (page) {
            "checker" -> checker()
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

    override fun onDestroy() {
        form?.dispose()
        super.onDestroy()
    }

    private fun open(page: String) = startActivity(Intent(this, SettingsActivity::class.java).putExtra("page", page))

    private fun section(name: String, block: LinearLayout.() -> Unit) {
        root.addView(Kit.label(this, name), Kit.lp(top = dp(this, 20), start = dp(this, 16), bottom = dp(this, 8)))
        root.addView(Kit.group(this, block))
    }

    private fun top() {
        root = Kit.screen(this, "Settings")
        form = SetupForm(this, store).also { root.addView(it.view) }
        section("Safety") {
            addView(Kit.navRow(context, R.drawable.ic_l_shield, "What it asks first", "It asks before sending, paying, deleting or calling") { open("checker") })
            addView(Kit.switchRow(context, "Show me the plan first", "It says what it will do and waits for your “start”", s.planCheck, R.drawable.ic_l_lock) { s = s.copy(planCheck = it) })
        }
        section("Talking") {
            addView(Kit.navRow(context, R.drawable.ic_l_wave, "Listening", "Waits ${seconds(s.endSilenceMs)} after you stop talking" + if (s.keepListening) " · stays open" else "") { open("turn") })
        }
        section("Look") {
            addView(Kit.navRow(context, R.drawable.ic_l_theme, "Look", "${themeName(s.theme)} · " + if (s.reduceMotion) "less motion" else "full motion") { open("look") })
        }
        section("Parachute") {
            addView(Kit.navRow(context, R.drawable.ic_l_assist, "Ways to open it", if (AssistService.held(context)) "Power button, tile, app button" else "Tile and app button · power button not set") { open("calling") })
            addView(Kit.navRow(context, R.drawable.ic_l_pulse, "Self-test", "Checks everything without AI") { startActivity(Intent(context, SelfTestActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_l_help, "Help", "What to say, how to open and stop Parachute") { startActivity(Intent(context, HelpActivity::class.java)) })
        }
        root.addView(Kit.soft(this, "Parachute ${runCatching { Core.nativeVersion().substringAfterLast(' ') }.getOrDefault("")} · open source, Apache-2.0", 13f).apply { gravity = android.view.Gravity.CENTER }, Kit.lp(top = dp(this, 24)))
        Kit.enter(root)
    }

    private fun checker() {
        root = Kit.screen(this, "Safety")
        root.addView(Kit.label(this, "It always asks you before"), Kit.lp(start = dp(this, 16), bottom = dp(this, 8)))
        root.addView(Kit.group(this) {
            for (what in listOf("Sending messages and email", "Paying or buying", "Deleting", "Posting in public", "Calling and installing")) {
                addView(Kit.line(context, R.drawable.ic_l_ok, what))
            }
        })
        section("If you do not answer") {
            addView(Kit.line(context, R.drawable.ic_l_minus, "It does not do it", "A risky step waits for your tap on the pill. Your voice or the notification cannot say yes. No answer means no."))
            addView(Kit.line(context, R.drawable.ic_l_stopc, "Stop at any time", "The red button on the pill, Stop in the notification, or the tile."))
        }
        section("Before it starts") {
            addView(Kit.switchRow(context, "Show me the plan first", "It says what it will do and waits for your “start”", s.planCheck, R.drawable.ic_l_lock) { s = s.copy(planCheck = it) })
        }
        root.addView(Kit.label(this, "Checking the result · for experts"), Kit.lp(top = dp(this, 20), start = dp(this, 16)))
        root.addView(Kit.soft(this, "After the work, a second look decides whether the task is really done. It works without any of this."), Kit.lp(top = dp(this, 4), start = dp(this, 16), end = dp(this, 16)))
        fields["checkModel"] = Kit.field(root, "Model for the check (optional)", s.checkModel, "e.g. claude-haiku-4-5", helper = "Leave empty and Parachute picks a fast one.")
        Kit.enter(root)
    }

    private fun turn() {
        root = Kit.screen(this, "Listening")
        root.addView(Kit.label(this, "How long it waits after you stop talking"), Kit.lp(start = dp(this, 16), bottom = dp(this, 8)))
        val hint = Kit.text(this, turnTitle(s.endSilenceMs), 16f)
        val more = Kit.soft(this, turnHint(s))
        // The exact silence, 300 to 2000 ms in steps of 50; a preset moves it, moving it makes the value your own.
        val slider = android.widget.SeekBar(this).apply {
            max = (2000 - 300) / 50
            progress = (s.endSilenceMs - 300) / 50
            progressTintList = android.content.res.ColorStateList.valueOf(Kit.col(context, R.color.primary))
            thumbTintList = android.content.res.ColorStateList.valueOf(Kit.col(context, R.color.primary))
            contentDescription = "Silence that ends your turn"
            setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(bar: android.widget.SeekBar?, value: Int, fromUser: Boolean) {
                    if (!fromUser) return
                    s = s.copy(turnMs = 300 + value * 50)
                    hint.text = turnTitle(s.endSilenceMs); more.text = turnHint(s)
                }
                override fun onStartTrackingTouch(bar: android.widget.SeekBar?) = Unit
                override fun onStopTrackingTouch(bar: android.widget.SeekBar?) = Unit
            })
        }
        root.addView(Kit.segmented(this, TurnPreset.values().map { it.id to it.label }, s.turn) {
            s = s.copy(turn = it, turnMs = 0)
            slider.progress = (s.endSilenceMs - 300) / 50
            hint.text = turnTitle(s.endSilenceMs); more.text = turnHint(s)
        })
        root.addView(Kit.group(this) {
            addView(Kit.pad(context) {
                addView(hint); addView(more, Kit.lp(top = dp(context, 2)))
                addView(slider, Kit.lp(Kit.MATCH, dp(context, 48), top = dp(context, 4)))
            })
            addView(Kit.switchRow(context, "Wait for unfinished sentences", "“Open the clock and…” is clearly not finished: it waits for the rest", s.smartTurn, R.drawable.ic_l_wave) { s = s.copy(smartTurn = it) })
            addView(Kit.switchRow(context, "Let me interrupt while it speaks", "Talking while Parachute speaks stops its speech", s.bargeIn, R.drawable.ic_l_mic) { s = s.copy(bargeIn = it) })
        }, Kit.lp(top = dp(this, 12)))
        section("After a task") {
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
            addView(Kit.switchRow(context, "Reduce motion", "Stills the smoke in the app, the pill and the screen glow. The phone's “Remove animations” does the same.", s.reduceMotion, R.drawable.ic_l_pulse) { s = s.copy(reduceMotion = it) })
        }, Kit.lp(top = dp(this, 12)))
        Kit.enter(root)
    }

    private fun calling() {
        root = Kit.screen(this, "Ways to open it")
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

    private fun turnTitle(ms: Int) = "It waits ${seconds(ms)}, then starts"

    /** 600 → "0.6 seconds", 1000 → "1 second". */
    private fun seconds(ms: Int): String = if (ms == 1000) "1 second" else "%.2f".format(java.util.Locale.US, ms / 1000.0).trimEnd('0').trimEnd('.') + " seconds"

    private fun themeName(theme: String) = when (theme) { "light" -> "Light"; "dark" -> "Dark"; else -> "Follows the phone" }

    private fun turnHint(s: AppSettings) = when {
        s.turnMs > 0 -> "Your own value. A preset above sets it back."
        TurnPreset.of(s.turn) == TurnPreset.PATIENT -> "Patient: good if you pause to think."
        TurnPreset.of(s.turn) == TurnPreset.NORMAL -> "Normal: right for most people."
        else -> "Fast: quick, but may cut in on a pause."
    }

    private fun save(): AppSettings {
        // Other pages and the welcome steps may have changed other settings: take theirs, keep this page's own.
        val disk = store.load()
        fun text(name: String, old: String) = fields[name]?.text?.toString()?.trim() ?: old
        s = when (page) {
            "checker" -> disk.copy(checkModel = text("checkModel", disk.checkModel), planCheck = s.planCheck)
            "turn" -> disk.copy(turn = s.turn, turnMs = s.turnMs, smartTurn = s.smartTurn, bargeIn = s.bargeIn, keepListening = s.keepListening)
            "look" -> disk.copy(theme = s.theme, reduceMotion = s.reduceMotion)
            "calling" -> disk
            else -> disk.copy(planCheck = s.planCheck)
        }
        store.save(s)
        form?.let { s = it.save() }
        return s
    }
}
