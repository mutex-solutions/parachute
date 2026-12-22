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
import dev.parachute.android.app.Problems
import dev.parachute.android.assist.AssistService
import kotlin.concurrent.thread

/**
 * Settings (LAB/design/spec.md §6.3). The first page is a short list; each row opens its own page of this same
 * activity (the "page" extra): AI model and key, Safety, Voice, Listening, Appearance, Access and shortcuts.
 * Everything is saved when a page is left (and before a model test). Keys are shown as dots and stored sealed
 * ([SettingsStore]).
 */
class SettingsActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var s: AppSettings
    private lateinit var root: LinearLayout
    private var page = "root"
    /** True once this page has been on screen. */
    private var drawn = false
    /** Text fields of this page, by the setting they hold. */
    private val fields = HashMap<String, EditText>()
    private var status: Kit.Status? = null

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
        // Coming back keeps the place on the page; the entrance plays only the first time.
        val y = if (drawn) Kit.scroller(root)?.scrollY ?: 0 else 0
        when (page) {
            "model" -> model()
            "checker" -> checker()
            "voice" -> voice()
            "turn" -> turn()
            "look" -> look()
            "calling" -> calling()
            else -> top()
        }
        if (!drawn) Kit.enter(root) else if (y > 0) Kit.scroller(root)?.let { v -> v.post { v.scrollTo(0, y) } }
        drawn = true
    }

    override fun onPause() {
        save()
        super.onPause()
    }

    private fun open(page: String) = startActivity(Intent(this, SettingsActivity::class.java).putExtra("page", page))

    private fun section(name: String, first: Boolean = false, block: LinearLayout.() -> Unit) {
        Kit.section(root, name, first)
        root.addView(Kit.group(this, block))
    }

    /** Rows of the "Show me the plan first" switch, the same on the first page and under Safety. */
    private fun LinearLayout.planSwitch() =
        addView(Kit.switchRow(context, "Show me the plan first", "Shows the steps and waits for your OK", s.planCheck, R.drawable.ic_l_list) { s = s.copy(planCheck = it) })

    private fun top() {
        root = Kit.screen(this, "Settings")
        val speaks = if (s.speak) "speaks replies" else "silent replies"
        section("The AI", first = true) {
            addView(Kit.navRow(context, R.drawable.ic_l_key, "AI model and key", if (s.ready) "${if (s.baseUrl.isNotBlank()) "Custom server" else if (s.api == "openai") "OpenAI-compatible" else "Anthropic"} · ${s.model}" else "Not set yet · tap to add your key") { open("model") })
            addView(Kit.navRow(context, R.drawable.ic_l_shield, "Safety", "Asks before sending, paying or deleting") { open("checker") })
            planSwitch()
        }
        section("Talking") {
            addView(Kit.navRow(context, R.drawable.ic_l_speaker, "Voice", (if (s.elevenKey.isNotEmpty()) "ElevenLabs voice" else "The phone’s own voice") + " · " + speaks) { open("voice") })
            addView(Kit.navRow(context, R.drawable.ic_l_wave, "Listening", "Waits ${seconds(s.endSilenceMs)} after you stop talking") { open("turn") })
        }
        section("App") {
            addView(Kit.navRow(context, R.drawable.ic_l_theme, "Appearance", "${themeName(s.theme)} · " + if (s.reduceMotion) "less motion" else "full motion") { open("look") })
            addView(Kit.navRow(context, R.drawable.ic_l_assist, "Access and shortcuts", if (AssistService.held(context)) "Power button, tile and permissions" else "The power button is not set up") { open("calling") })
            addView(Kit.navRow(context, R.drawable.ic_l_pulse, "Self-test", "Checks this phone, without AI") { startActivity(Intent(context, SelfTestActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_l_help, "Help", "What to say, how to start and stop") { startActivity(Intent(context, HelpActivity::class.java)) })
        }
        root.addView(Kit.soft(this, "Parachute ${runCatching { Core.nativeVersion().substringAfterLast(' ') }.getOrDefault("")} · open source, Apache-2.0", 13f).apply { gravity = android.view.Gravity.CENTER }, Kit.lp(top = dp(this, 24)))
    }

    private fun model() {
        root = Kit.screen(this, "AI model and key")
        root.addView(Kit.soft(this, "Parachute thinks with an AI model that you pay for yourself. Paste the key from your provider; nothing else is needed."), Kit.lp(start = dp(this, 16), end = dp(this, 16), bottom = dp(this, 4)))
        fields["key"] = Kit.field(root, "API key", s.key, "paste it here", secret = true, helper = "Stored encrypted on this phone. Parachute has no server: the key goes only to your provider.")
        root.addView(Kit.label(this, "Provider"), Kit.lp(top = dp(this, 20), start = dp(this, 16), bottom = dp(this, 8)))
        root.addView(Kit.segmented(this, listOf("anthropic" to "Anthropic", "openai" to "OpenAI-compatible"), s.api) {
            val was = s.api
            s = s.copy(api = it)
            status?.hide() // The result was the other provider's.
            // The model name follows the provider as long as it is still the suggested one.
            fields["model"]?.let { m -> if (m.text.isBlank() || m.text.toString() == Problems.defaultModel(was)) m.setText(Problems.defaultModel(it)) }
        })
        fields["model"] = Kit.field(root, "Model", s.model.ifBlank { Problems.defaultModel(s.api) }, "model name", helper = "The name the provider gives the model, for example ${Problems.defaultModel(s.api)}.")
        fields["baseUrl"] = Kit.field(root, "Address (optional)", s.baseUrl, "the provider’s own", helper = "Leave empty unless you use a gateway or a model on your own network (https://…, or http:// at home).")
        root.addView(Kit.filledButton(this, "Save and test") { test() }, Kit.lp(Kit.WRAP, Kit.WRAP, top = dp(this, 20)))
        // The result row: green "Works · 0.8 s", or red with the plain reason and what to do.
        val line = Kit.Status(this)
        status = line
        root.addView(line.view, Kit.lp(top = dp(this, 12)))
        // A result belongs to what was tested: any edit takes it away.
        val stale = object : android.text.TextWatcher {
            override fun beforeTextChanged(t: CharSequence?, a: Int, b: Int, c: Int) = Unit
            override fun onTextChanged(t: CharSequence?, a: Int, b: Int, c: Int) = Unit
            override fun afterTextChanged(t: android.text.Editable?) { line.hide() }
        }
        for (name in listOf("baseUrl", "model", "key")) fields[name]?.addTextChangedListener(stale)
    }

    private fun checker() {
        root = Kit.screen(this, "Safety")
        section("It always asks you before", first = true) {
            // One card to read, not five rows that look as if they could be tapped.
            addView(Kit.pad(context) {
                for ((i, what) in listOf("Sending messages and email", "Paying or buying", "Deleting", "Posting in public", "Calling", "Installing apps").withIndex()) {
                    addView(Kit.row(context) {
                        addView(Kit.icon(context, R.drawable.ic_check, R.color.primary, 20), Kit.lp(dp(context, 20), dp(context, 20), start = dp(context, 6), end = dp(context, 18)))
                        addView(Kit.text(context, what, 16f), Kit.lp(0, Kit.WRAP, 1f))
                    }, Kit.lp(top = if (i == 0) 0 else dp(context, 12)))
                }
            })
        }
        Kit.section(root, "Your answer")
        root.addView(Kit.fact(this, R.drawable.ic_l_shield, "Risky steps need your tap", "Only the button on the pill says yes. Voice and notifications can only say no. No answer means no."))
        root.addView(Kit.fact(this, R.drawable.ic_l_stopc, "Stop at any time", "Tap Stop on the pill, the notification or the tile."))
        section("Every request") { planSwitch() }
        Kit.section(root, "Checking the result · optional")
        root.addView(Kit.soft(this, "After each task Parachute checks that it is really done. You can leave both empty."), Kit.lp(start = dp(this, 8), end = dp(this, 8)))
        fields["checkModel"] = Kit.field(root, "Model for the check", s.checkModel, "Same as your AI model", helper = "A faster model can make the check shorter.")
        fields["jevKey"] = Kit.field(root, "TypeSafe Jev key", s.jevKey, "Not set", secret = true, helper = "Jev is an outside service. With a key, your request and the screen text also go to it for the check.")
    }

    private fun voice() {
        root = Kit.screen(this, "Voice")
        section("Speaking", first = true) {
            addView(Kit.switchRow(context, "Speak replies", "Says “On it” and the result out loud", s.speak, R.drawable.ic_l_speaker) { s = s.copy(speak = it) })
        }
        Kit.section(root, "A more natural voice · optional")
        fields["elevenKey"] = Kit.field(root, "ElevenLabs key", s.elevenKey, "Not set", secret = true, helper = "Without a key Parachute uses this phone’s own voice and hearing, for free. With one, it hears and speaks better.")
        section("Microphone") {
            addView(MicMeter.row(context))
        }
    }

    private fun turn() {
        root = Kit.screen(this, "Listening")
        Kit.section(root, "When you stop talking", first = true)
        val hint = Kit.text(this, turnTitle(s.endSilenceMs), 16f)
        val more = Kit.soft(this, turnHint(s))
        // The exact silence, 300 to 2000 ms in steps of 50; a preset moves it, moving it makes the value your own.
        var presets: LinearLayout? = null
        val slider = dev.parachute.android.app.Slider(this).apply {
            max = (2000 - 300) / 50
            progress = (s.endSilenceMs - 300) / 50
            contentDescription = "How long it waits after you stop talking"
            stateDescription = seconds(s.endSilenceMs)
            setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(bar: android.widget.SeekBar?, value: Int, fromUser: Boolean) {
                    if (!fromUser) return
                    s = s.copy(turnMs = 300 + value * 50)
                    presets?.let { Kit.pick(it, "") }
                    hint.text = turnTitle(s.endSilenceMs); more.text = turnHint(s)
                    stateDescription = seconds(s.endSilenceMs)
                }
                override fun onStartTrackingTouch(bar: android.widget.SeekBar?) = Unit
                override fun onStopTrackingTouch(bar: android.widget.SeekBar?) = Unit
            })
        }
        presets = Kit.segmented(this, TurnPreset.values().map { it.id to it.label }, if (s.turnMs > 0) "" else s.turn) {
            s = s.copy(turn = it, turnMs = 0)
            slider.progress = (s.endSilenceMs - 300) / 50
            slider.stateDescription = seconds(s.endSilenceMs)
            hint.text = turnTitle(s.endSilenceMs); more.text = turnHint(s)
        }
        root.addView(presets)
        root.addView(Kit.group(this) {
            addView(Kit.pad(context) {
                addView(hint); addView(more, Kit.lp(top = dp(context, 2)))
                addView(slider, Kit.lp(Kit.MATCH, dp(context, 48), top = dp(context, 4)))
                addView(Kit.row(context) {
                    addView(Kit.soft(context, "Faster", 12f), Kit.lp(0, Kit.WRAP, 1f))
                    addView(Kit.soft(context, "More patient", 12f))
                })
            })
            addView(Kit.switchRow(context, "Wait for unfinished sentences", "After “Open the clock and…” Parachute waits for the rest", s.smartTurn, R.drawable.ic_l_wave) { s = s.copy(smartTurn = it) })
            addView(Kit.switchRow(context, "Let me interrupt", "Start talking and Parachute stops speaking", s.bargeIn, R.drawable.ic_l_mic) { s = s.copy(bargeIn = it) })
        }, Kit.lp(top = dp(this, 12)))
        section("After a task") {
            addView(Kit.switchRow(context, "Stay open until I close it", "Parachute listens for your next request, no tap needed. The microphone stays on while the pill is on screen.", s.keepListening, R.drawable.ic_l_mic) { s = s.copy(keepListening = it) })
        }
    }

    private fun look() {
        root = Kit.screen(this, "Appearance")
        // Android 11 has no light or dark setting for a single app: it follows the phone there.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            Kit.section(root, "Theme", first = true)
            root.addView(Kit.segmented(this, listOf("system" to "System", "light" to "Light", "dark" to "Dark"), s.theme) {
                s = s.copy(theme = it)
                save()
                Kit.applyTheme(this, it)
            })
        }
        root.addView(Kit.group(this) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) addView(Kit.navRow(context, R.drawable.ic_l_theme, "Colors follow your wallpaper", "Tap to change the wallpaper or the colors") { system(Intent(Intent.ACTION_SET_WALLPAPER)) })
            addView(Kit.switchRow(context, "Reduce motion", "Calms the moving colors in the app, on the pill and around the screen", s.reduceMotion, R.drawable.ic_l_pulse) { s = s.copy(reduceMotion = it) })
        }, Kit.lp(top = dp(this, 12)))
    }

    /** Opens a screen of the phone. Some phones lack some of them: then nothing happens, not a crash. */
    private fun system(vararg options: Intent) { options.firstOrNull { i -> runCatching { startActivity(i) }.isSuccess } }

    private fun calling() {
        root = Kit.screen(this, "Access and shortcuts")
        val held = AssistService.held(this)
        val tile = getSharedPreferences("app", MODE_PRIVATE).getBoolean("tile_added", false)
        section("From any app", first = true) {
            addView(way(R.drawable.ic_l_assist, "Power button", if (held) "Hold it, or swipe up from a bottom corner" else "Choose Parachute as your digital assistant", held, "Set up") { system(AssistService.settingsIntent(), Intent(android.provider.Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS)) })
            addView(way(R.drawable.ic_l_toggle, "Quick Settings tile", if (tile) "One tap to talk, one tap to stop" else if (Build.VERSION.SDK_INT >= 33) "Swipe down from the top and tap it" else "Swipe down twice, tap the pencil, then drag Parachute up", tile, if (Build.VERSION.SDK_INT >= 33) "Add" else null) { addTile() })
        }
        root.addView(Kit.fact(this, R.drawable.ic_l_phone, "App icon", "Hold the icon, then tap Talk"), Kit.lp(top = dp(this, 8)))
        section("Permissions") {
            val access = PermissionActivity.granted(context, PermissionActivity.ACCESSIBILITY)
            val mic = PermissionActivity.granted(context, PermissionActivity.MICROPHONE)
            val notes = getSystemService(android.app.NotificationManager::class.java).areNotificationsEnabled()
            addView(way(R.drawable.ic_l_mic, "Microphone", if (mic) "On only while the pill is on screen" else "Off · Parachute cannot hear you", mic, "Allow") { if (mic) appDetails() else PermissionActivity.show(context, PermissionActivity.MICROPHONE) })
            addView(way(R.drawable.ic_l_access, "Accessibility", if (access) "Reads the screen and taps for you" else "Off · Parachute cannot act on the screen", access, "Turn on") { if (access) system(Intent(android.provider.Settings.ACTION_ACCESSIBILITY_SETTINGS)) else PermissionActivity.show(context, PermissionActivity.ACCESSIBILITY) })
            addView(way(R.drawable.ic_l_bell, "Notifications", if (notes) "Show progress and a Stop button" else "Off · turn on to see progress", notes, "Turn on") { system(Intent(android.provider.Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(android.provider.Settings.EXTRA_APP_PACKAGE, packageName)) })
        }
        root.addView(Kit.group(this) {
            addView(Kit.navRow(context, R.drawable.ic_l_replay, "Go through the setup again", "Microphone, accessibility and AI key") { startActivity(Intent(context, OnboardingActivity::class.java)) })
        }, Kit.lp(top = dp(this, 24)))
    }

    /** A way in or a permission: a green mark when it is there, else a button that leads to it. */
    private fun way(icon: Int, title: String, sub: String, on: Boolean, action: String?, onClick: () -> Unit) =
        Kit.line(this, icon, title, sub, if (on) Kit.icon(this, R.drawable.ic_l_ok, R.color.ok).apply { contentDescription = "On" } else action?.let { Kit.smallButton(this, it, primary = false, onClick = onClick) }, onClick = if (on || action != null) onClick else null)

    private fun appDetails() = system(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", packageName, null)))

    /** Android 13+: the system's own dialog adds the tile; when it is there already, a tap says how to use it. */
    private fun addTile() {
        if (Build.VERSION.SDK_INT < 33) return
        runCatching {
            getSystemService(android.app.StatusBarManager::class.java).requestAddTileService(
                android.content.ComponentName(this, dev.parachute.android.assist.ParachuteTile::class.java), getString(R.string.tile_label),
                android.graphics.drawable.Icon.createWithResource(this, R.drawable.ic_parachute_small), mainExecutor,
            ) { result ->
                if (result == android.app.StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED || result == android.app.StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED) {
                    getSharedPreferences("app", MODE_PRIVATE).edit().putBoolean("tile_added", true).apply()
                    if (!isDestroyed && page == "calling") calling()
                }
            }
        }
    }

    private fun turnTitle(ms: Int) = "Parachute starts after ${seconds(ms)} of silence"

    /** 600 → "0.6 seconds", 1000 → "1 second". */
    private fun seconds(ms: Int): String = if (ms == 1000) "1 second" else "%.2f".format(java.util.Locale.US, ms / 1000.0).trimEnd('0').trimEnd('.') + " seconds"

    private fun themeName(theme: String) = when (theme) { "light" -> "Light"; "dark" -> "Dark"; else -> "Follows the phone" }

    private fun turnHint(s: AppSettings) = when {
        s.turnMs > 0 -> "Your own setting. Pick one above to go back."
        TurnPreset.of(s.turn) == TurnPreset.PATIENT -> "Good if you pause to think."
        TurnPreset.of(s.turn) == TurnPreset.NORMAL -> "Right for most people."
        else -> "Quick, but it may cut in when you pause."
    }

    private fun save(): AppSettings {
        // Other pages and the welcome steps may have changed other settings: take theirs, keep this page's own.
        val disk = store.load()
        fun text(name: String, old: String) = fields[name]?.text?.toString()?.trim() ?: old
        s = when (page) {
            // No key yet: the suggested model name alone must not make the app look set up.
            "model" -> text("key", disk.key).let { key -> disk.copy(api = s.api, baseUrl = text("baseUrl", disk.baseUrl), key = key, model = text("model", disk.model).let { if (key.isEmpty() && it == Problems.defaultModel(s.api)) "" else it }) }
            "checker" -> disk.copy(checkModel = text("checkModel", disk.checkModel), jevKey = text("jevKey", disk.jevKey), planCheck = s.planCheck)
            "voice" -> disk.copy(speak = s.speak, elevenKey = text("elevenKey", disk.elevenKey))
            "turn" -> disk.copy(turn = s.turn, turnMs = s.turnMs, smartTurn = s.smartTurn, bargeIn = s.bargeIn, keepListening = s.keepListening)
            "look" -> disk.copy(theme = s.theme, reduceMotion = s.reduceMotion)
            "root" -> disk.copy(planCheck = s.planCheck)
            else -> disk
        }
        if (!store.save(s)) android.widget.Toast.makeText(this, "This phone could not encrypt the key, so it was not saved. Try again.", android.widget.Toast.LENGTH_LONG).show()
        return s
    }

    private fun test() {
        val now = save()
        val line = status ?: return
        if (now.key.isBlank()) { line.warn("Paste your key first."); return }
        if (now.model.isBlank()) { line.warn("Enter the model name."); return }
        if (!Problems.online(this) && !Problems.onThisPhone(now.baseUrl)) { line.bad(Problems.noNetwork.line); return }
        line.working("Asking ${now.model}…")
        thread {
            val text = ModelTest.run(now)
            runOnUiThread {
                // The answer is about what was tested: not about another key, model or provider entered meanwhile.
                fun same(name: String, value: String) = fields[name]?.text?.toString()?.trim() == value
                val here = s.api == now.api && same("key", now.key) && same("model", now.model) && same("baseUrl", now.baseUrl)
                if (store.markTested(now, ModelTest.ok(text)) && here) {
                    if (ModelTest.ok(text)) { Problems.remember(this, null); line.ok("$text · saved. Parachute is ready to use this model.") } else line.bad(text)
                }
            }
        }
    }
}
