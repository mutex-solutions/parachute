package dev.parachute.android.app

import android.app.Activity
import android.content.ClipboardManager
import android.text.Editable
import android.text.TextWatcher
import android.text.method.PasswordTransformationMethod
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.InputMethodManager
import android.widget.ArrayAdapter
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ListPopupWindow
import android.widget.TextView
import dev.parachute.android.AppSettings
import dev.parachute.android.R
import dev.parachute.android.SettingsStore
import dev.parachute.android.app.Kit.dp
import kotlin.concurrent.thread

/**
 * The one setup form: the cards Model, Voice in, Voice out and Done-checker, and "Save and test". The welcome
 * screen and Settings both show it; its wording is the same as in the desktop's Settings window. The model list is
 * read by itself once there is a key. [save] stores what is typed (call it when the screen is left); [onTested] runs
 * after "Save and test" with whether the model answered.
 */
class SetupForm(private val a: Activity, private val store: SettingsStore, private val onTested: (Boolean) -> Unit = {}) {
    val view: LinearLayout = Kit.column(a)

    private val start = store.load()
    private var provider = SetupCheck.providerOf(start)
    private var voiceIn = start.voiceIn
    private var voiceOut = start.voiceOut
    /** The model was chosen by the person (or saved before): a new list does not replace it. */
    private var modelChosen = start.model.isNotBlank()
    private var models: List<String> = emptyList()
    /** Set while the form itself writes into a field. */
    private var filling = false
    private var disposed = false
    /** What the last model test said to fix, while its line is shown. */
    private var modelFix: String? = null
    /** Goes up with every edit; the result of an older test or list call is dropped. */
    private var testSeq = 0
    private var listSeq = 0
    private var listedFor = ""
    private var listing = false
    /**
     * The key was typed for another provider: it is sent nowhere until it changes or "Save and test" is tapped.
     * Kept in the store, so leaving to copy the right key and coming back does not send it either.
     */
    private var foreignKey: Boolean by store::foreignKey
    /** "Save and test" was tapped before the model list was there: test once it is. */
    private var testWhenListed = false
    private val refresh = Runnable { loadModels() }

    private lateinit var providerBox: Picker
    private lateinit var address: EditText
    private lateinit var key: EditText
    private lateinit var model: EditText
    private lateinit var modelHelp: TextView
    private lateinit var jevKey: EditText
    private lateinit var elevenKey: EditText
    private lateinit var speechUrl: EditText
    private val elevenBox = Kit.column(a) { elevenKey = secret(this, "ElevenLabs key", start.elevenKey, "Paste your key") }
    private val serverBox = Kit.column(a) { speechUrl = Kit.field(this, "Speech server address", start.speechUrl, "e.g. http://192.168.1.20:8000/v1") }
    private val inExtra = Kit.column(a)
    private val outExtra = Kit.column(a)
    private val marks = List(4) { Kit.Status(a) }
    private val summary = Kit.Status(a)
    private val button = Kit.filledButton(a, "Save and test") { test() }

    init {
        card("Model", "The AI that plans the work.", marks[0]) {
            providerBox = Picker(this, "Provider", SetupCheck.PROVIDERS, provider) { pickProvider(it) }
            address = Kit.field(this, "Address", start.baseUrl.ifBlank { SetupCheck.defaultAddress(provider) }, addressHint())
            key = secret(this, "API key", start.key, "Paste your key")
            val open = Kit.iconButton(a, R.drawable.ic_chevron, "Show the models") { chooseModel() }.apply { rotation = 90f; val p = dp(a, 8); setPadding(p, p, p, p) }
            model = Kit.field(this, "Model", start.model, "Pick or type a model", trailing = open)
            modelHelp = Kit.soft(a, NEED_KEY, 12f)
            addView(modelHelp, Kit.lp(top = dp(a, 4), start = dp(a, 16), end = dp(a, 16)))
        }
        card("Voice in", "How Parachute hears you.", marks[1]) {
            Picker(this, "Voice in", listOf("phone" to "This phone's speech recognition", "elevenlabs" to "ElevenLabs", "server" to "Your own speech server"), voiceIn) { voiceIn = it; edited(); placeExtras() }
            addView(inExtra)
        }
        card("Voice out", "How Parachute answers aloud.", marks[2]) {
            Picker(this, "Voice out", listOf("phone" to "This phone's voice", "elevenlabs" to "ElevenLabs", "server" to "Your own speech server", "off" to "Off"), voiceOut) { voiceOut = it; edited(); placeExtras() }
            addView(outExtra)
        }
        card("Done-checker", "TypeSafe Jev double-checks that a task is really done before Parachute says so. Optional, recommended.", marks[3]) {
            jevKey = secret(this, "TypeSafe Jev key", start.jevKey, "Paste your key (optional)")
            addView(Kit.soft(a, "With a key, your request and the screen text also go to TypeSafe for the check.", 12f), Kit.lp(top = dp(a, 4), start = dp(a, 16), end = dp(a, 16)))
        }
        view.addView(button, Kit.lp(top = dp(a, 4)))
        view.addView(summary.view, Kit.lp(top = dp(a, 12)))
        placeExtras()

        for (e in listOf(elevenKey, speechUrl, jevKey)) onEdit(e) { edited() }
        for (e in listOf(address, key)) {
            onEdit(e) { edited(); if (e === key) { foreignKey = false; guessProvider(); listSoon() } else holdList() }
            val outline = e.onFocusChangeListener
            e.setOnFocusChangeListener { v, focused -> outline.onFocusChange(v, focused); if (!focused) loadModels() }
        }
        onEdit(model) { edited(); modelChosen = model.text.isNotBlank(); if (models.isNotEmpty()) help(found()) }
        loadModels()
    }

    /** Stores the form over the settings on disk (other screens may have changed other settings) and returns them. */
    fun save(): AppSettings {
        fun EditText.value() = text.toString().trim()
        val base = SetupCheck.savedAddress(provider, address.value())
        return store.load().copy(
            api = if (provider == "anthropic") "anthropic" else "openai",
            baseUrl = base,
            key = key.value(),
            // Another server without an address must never fall back to OpenAI's: without a model nothing runs.
            model = if (provider == "other" && base.isEmpty()) "" else model.value(),
            jevKey = jevKey.value(), elevenKey = elevenKey.value(), speechUrl = speechUrl.value(),
            voiceIn = voiceIn, voiceOut = voiceOut,
        ).also { store.save(it) }
    }

    /** The screen goes away or draws a new form: nothing of this one may arrive later. */
    fun dispose() { disposed = true; view.removeCallbacks(refresh) }

    // ---- building ----------------------------------------------------------------------------------------------

    private fun card(title: String, help: String, mark: Kit.Status, fill: LinearLayout.() -> Unit) {
        view.addView(Kit.card(a, 16) {
            addView(Kit.title(context, title))
            addView(Kit.soft(context, help), Kit.lp(top = dp(context, 2), bottom = dp(context, 4)))
            fill()
            addView(mark.view, Kit.lp(top = dp(context, 12)))
        }, Kit.lp(bottom = dp(a, 12)))
    }

    /** A key field. The button at its end is "Paste" while it is empty, then "Show" / "Hide". */
    private fun secret(parent: LinearLayout, label: String, value: String, hint: String): EditText {
        lateinit var e: EditText
        lateinit var b: TextView
        var shown = false
        fun paint() {
            b.text = if (e.text.isEmpty()) "Paste" else if (shown) "Hide" else "Show"
            e.transformationMethod = if (shown) null else PasswordTransformationMethod.getInstance()
        }
        b = Kit.textButton(a, "Paste") {
            if (e.text.isEmpty()) {
                val clip = a.getSystemService(ClipboardManager::class.java).primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.coerceToText(a)?.toString()?.trim().orEmpty()
                if (clip.isEmpty()) e.requestFocus() else { e.setText(clip); e.setSelection(e.length()) }
            } else {
                shown = !shown
                paint()
                e.setSelection(e.length())
            }
        }.apply { minHeight = dp(a, 40); setPadding(dp(a, 12), 0, dp(a, 12), 0) }
        e = Kit.field(parent, label, value, hint, secret = true, trailing = b)
        paint()
        onEdit(e) { if (e.text.isEmpty()) shown = false; paint() }
        return e
    }

    /** An outlined box that shows the chosen option and opens the list of all of them. */
    private inner class Picker(parent: LinearLayout, label: String, val options: List<Pair<String, String>>, selected: String, onPick: (String) -> Unit) {
        private val value = Kit.text(a, "", 16f)
        private val box = Kit.row(a) {
            background = Kit.pressable(a, 0, 8).apply { addLayer(Kit.round(0, dp(a, 8).toFloat(), dp(a, 1), Kit.col(a, R.color.outline))) }
            setPadding(dp(a, 16), dp(a, 8), dp(a, 12), dp(a, 8))
            minimumHeight = dp(a, 56)
            addView(Kit.column(a) { addView(Kit.text(a, label, 12f, R.color.primary)); addView(value, Kit.lp(top = dp(a, 2))) }, Kit.lp(0, Kit.WRAP, 1f))
            addView(Kit.icon(a, R.drawable.ic_chevron).apply { rotation = 90f })
        }

        init {
            show(selected)
            box.setOnClickListener { menu(box, options.map { it.second }, value.text.toString()) { i -> show(options[i].first); onPick(options[i].first) } }
            parent.addView(box, Kit.lp(top = dp(a, 10)))
        }

        fun show(id: String) {
            value.text = options.first { it.first == id }.second
            box.contentDescription = value.text
        }
    }

    /** A Material menu under [anchor], as wide as it. */
    private fun menu(anchor: View, items: List<String>, selected: String, onPick: (Int) -> Unit) {
        a.getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(view.windowToken, 0)
        val popup = ListPopupWindow(a)
        popup.anchorView = anchor
        popup.isModal = true
        popup.width = anchor.width
        popup.height = if (items.size > 6) dp(a, 320) else ViewGroup.LayoutParams.WRAP_CONTENT
        popup.verticalOffset = dp(a, 4)
        popup.setBackgroundDrawable(Kit.round(Kit.col(a, R.color.surface_high), dp(a, 16).toFloat()))
        popup.setAdapter(object : ArrayAdapter<String>(a, 0, items) {
            override fun getView(position: Int, old: View?, parent: ViewGroup): View = ((old as? TextView) ?: Kit.text(a, "", 16f).apply {
                minHeight = dp(a, 48)
                gravity = android.view.Gravity.CENTER_VERTICAL
                setPadding(dp(a, 16), dp(a, 8), dp(a, 16), dp(a, 8))
            }).apply {
                text = items[position]
                setTextColor(Kit.col(a, if (items[position] == selected) R.color.primary else R.color.on_surface))
            }
        })
        popup.setOnItemClickListener { _, _, i, _ -> popup.dismiss(); onPick(i) }
        popup.show()
        items.indexOf(selected).takeIf { it > 0 }?.let { popup.setSelection(it) }
    }

    /** The key or address a voice choice needs, in the first card that needs it. */
    private fun placeExtras() {
        inExtra.removeAllViews()
        outExtra.removeAllViews()
        for ((id, box) in listOf("elevenlabs" to elevenBox, "server" to serverBox)) {
            if (voiceIn == id) inExtra.addView(box) else if (voiceOut == id) outExtra.addView(box)
            if (voiceIn == id && voiceOut == id) outExtra.addView(Kit.soft(a, if (id == "server") "Uses the address from Voice in." else "Uses the key from Voice in.", 12f), Kit.lp(top = dp(a, 4), start = dp(a, 16)))
        }
    }

    // ---- the model list ----------------------------------------------------------------------------------------

    private fun addressHint() = if (provider == "other") "e.g. http://localhost:11434/v1" else "e.g. ${SetupCheck.ANTHROPIC_URL}"

    private fun pickProvider(id: String, sameKey: Boolean = false) {
        if (id == provider) return
        val typed = address.text.toString().trim().trimEnd('/')
        provider = id
        foreignKey = !sameKey && key.text.isNotBlank()
        providerBox.show(id)
        fill(address, if (typed.isEmpty() || typed == SetupCheck.ANTHROPIC_URL || typed == SetupCheck.OPENAI_URL) SetupCheck.defaultAddress(id) else typed)
        address.hint = addressHint()
        fill(model, "")
        modelChosen = false
        edited()
        loadModels()
    }

    /** A pasted key tells its provider by its shape, as long as the address is a provider's own. */
    private fun guessProvider() {
        val found = Problems.providerOf(key.text.toString()) ?: return
        val own = address.text.toString().trim().trimEnd('/')
        if (found != provider && own == SetupCheck.defaultAddress(provider) && provider != "other") pickProvider(found, sameKey = true)
    }

    /** While an address is typed nothing is asked: the key must not go to a half-typed host. Leaving the field asks. */
    private fun holdList() {
        view.removeCallbacks(refresh)
        listSeq++
        listing = false
        listedFor = ""
        models = emptyList()
        help(LEAVE_ADDRESS)
    }

    private fun listSoon() { view.removeCallbacks(refresh); view.postDelayed(refresh, 700) }

    private fun loadModels() {
        view.removeCallbacks(refresh)
        if (disposed) return
        if (foreignKey) {
            // Drop a list call that is still under way and forget the last one.
            listSeq++
            listing = false
            listedFor = ""
            models = emptyList()
            help(SetupCheck.OTHER_KEY, wrong = true)
            return
        }
        val where = address.text.toString().trim()
        val secret = key.text.toString().trim()
        val wanted = "$provider\n$where\n$secret"
        if (wanted == listedFor) return
        listedFor = wanted
        val mine = ++listSeq
        models = emptyList()
        listing = false
        if (provider == "other" && where.isEmpty()) { help("Enter the address to see the models"); return }
        if (provider != "other" && secret.isEmpty()) { help(NEED_KEY); return }
        help("Looking for models…")
        listing = true
        val asked = provider
        thread(name = "parachute-models") {
            val got = SetupCheck.fetchModels(asked, where, secret)
            a.runOnUiThread {
                if (disposed || mine != listSeq) return@runOnUiThread
                models = SetupCheck.chatModels(got.ids)
                listing = false
                // A failed call may be tried again by leaving the field.
                if (got.fix != null) listedFor = ""
                if (got.fix == null && !modelChosen) fill(model, SetupCheck.pickDefault("", models))
                help(got.fix ?: found(), wrong = got.fix != null)
                sayOnce()
                if (testWhenListed) { testWhenListed = false; test() }
            }
        }
    }

    /** The line under the model field, red when the list could not be read. */
    private fun help(line: String, wrong: Boolean = false) {
        modelHelp.text = line
        val on = Kit.col(a, if (wrong) R.color.bad else R.color.on_surface)
        modelHelp.setTextColor(if (wrong) on else Kit.alpha(on, 0.86f))
    }

    /** The list and the test often fail for the same reason; the test's line is enough. */
    private fun sayOnce() { if (modelFix != null && modelHelp.text.toString() == modelFix) help("") }

    private fun found(): String {
        val now = model.text.toString().trim()
        return "Found ${models.size} model${if (models.size == 1) "" else "s"}" + if (now.isNotEmpty() && now !in models) " · $now is not in the list, check its name" else ""
    }

    private fun chooseModel() {
        if (models.isEmpty()) { listedFor = ""; loadModels(); return }
        menu(model.parent.parent as View, models, model.text.toString().trim()) { i -> model.setText(models[i]); model.setSelection(model.length()) }
    }

    // ---- save and test -----------------------------------------------------------------------------------------

    private fun test() {
        a.getSystemService(InputMethodManager::class.java).hideSoftInputFromWindow(view.windowToken, 0)
        // Pressing the button is a clear order: now the key may go to this provider.
        foreignKey = false
        view.clearFocus()
        loadModels()
        if (listing && model.text.isBlank()) { testWhenListed = true; summary.working("Looking for models…"); return }
        val s = save()
        val chosen = provider
        val mine = ++testSeq
        val app = a.applicationContext
        val checks = listOf<() -> SetupCheck.Result>({ SetupCheck.model(app, s, chosen) }, { SetupCheck.voiceIn(app, s) }, { SetupCheck.voiceOut(app, s) }, { SetupCheck.jev(s) })
        val results = arrayOfNulls<SetupCheck.Result>(checks.size)
        Kit.enable(button, false)
        summary.working("Saved · testing…")
        modelFix = null
        marks.forEach { it.working("Testing…") }
        checks.forEachIndexed { i, check ->
            thread(name = "parachute-check") {
                val r = runCatching(check).getOrElse { SetupCheck.Result(false, "It did not work. Try again.") }
                a.runOnUiThread {
                    if (disposed || mine != testSeq) return@runOnUiThread
                    results[i] = r
                    when (r.ok) { true -> marks[i].ok(r.line); false -> marks[i].bad(r.line); null -> marks[i].show(r.line, R.color.on_surface_variant, R.drawable.ic_l_info) }
                    if (i == 0) { modelFix = if (r.ok == false) r.line else null; sayOnce() }
                    if (results.all { it != null }) finished(results.map { it!! })
                }
            }
        }
    }

    private fun finished(results: List<SetupCheck.Result>) {
        Kit.enable(button, true)
        val works = results[0].ok == true
        store.modelTested = works
        if (works) Problems.remember(a, null)
        val wrong = results.indexOfFirst { it.ok == false }
        if (wrong < 0) summary.ok("Saved · everything works") else summary.bad("Saved · ${results.count { it.ok == false }} to fix above")
        if (wrong >= 0) marks[wrong].view.let { v -> v.post { v.requestRectangleOnScreen(android.graphics.Rect(0, -dp(a, 80), v.width, v.height)) } }
        onTested(works)
    }

    /** Any edit makes the last test stale. */
    private fun edited() {
        testSeq++
        testWhenListed = false
        modelFix = null
        marks.forEach { it.hide() }
        summary.hide()
        Kit.enable(button, true)
    }

    private fun fill(e: EditText, text: String) { filling = true; e.setText(text); filling = false }

    private fun onEdit(e: EditText, block: () -> Unit) = e.addTextChangedListener(object : TextWatcher {
        override fun beforeTextChanged(t: CharSequence?, a: Int, b: Int, c: Int) = Unit
        override fun onTextChanged(t: CharSequence?, a: Int, b: Int, c: Int) = Unit
        override fun afterTextChanged(t: Editable?) { if (!filling) block() }
    })

    private companion object { const val NEED_KEY = "Enter your key to see the models" }
    private val LEAVE_ADDRESS = "Tap another field when the address is complete"
}
