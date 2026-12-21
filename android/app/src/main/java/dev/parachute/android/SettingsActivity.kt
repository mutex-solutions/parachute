package dev.parachute.android

import android.app.Activity
import android.os.Bundle
import android.text.InputType
import android.widget.Button
import android.widget.CheckBox
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.RadioGroup
import android.widget.ScrollView
import android.widget.TextView
import org.json.JSONObject
import kotlin.concurrent.thread

/** Model, checker and voice settings. Keys are shown as dots and stored sealed ([SettingsStore]). */
class SettingsActivity : Activity() {
    private lateinit var store: SettingsStore
    private lateinit var api: RadioGroup
    private lateinit var baseUrl: EditText
    private lateinit var key: EditText
    private lateinit var model: EditText
    private lateinit var checkModel: EditText
    private lateinit var jevKey: EditText
    private lateinit var elevenKey: EditText
    private lateinit var speak: CheckBox
    private lateinit var status: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = SettingsStore(this)
        val s = store.load()
        val pad = (16 * resources.displayMetrics.density).toInt()
        val form = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(pad, pad, pad, pad) }
        fun label(text: String) = form.addView(TextView(this).apply { this.text = text; textSize = 13f; setPadding(0, pad / 2, 0, 0) })
        fun field(title: String, value: String, hint: String, secret: Boolean = false): EditText {
            label(title)
            return EditText(this).apply {
                setText(value)
                this.hint = hint
                isSingleLine = true
                inputType = if (secret) InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
                else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                form.addView(this)
            }
        }
        form.addView(TextView(this).apply { text = "Settings"; textSize = 22f })
        label("Model API")
        api = RadioGroup(this).apply {
            orientation = RadioGroup.HORIZONTAL
            addView(RadioButton(this@SettingsActivity).apply { id = ID_ANTHROPIC; text = "Anthropic Messages" })
            addView(RadioButton(this@SettingsActivity).apply { id = ID_OPENAI; text = "OpenAI chat" })
            check(if (s.api == "openai") ID_OPENAI else ID_ANTHROPIC)
        }
        form.addView(api)
        baseUrl = field("Base URL (empty = the provider's own; plain http only for hosts on your network)", s.baseUrl, "https://…  or  http://192.168.1.10:8317")
        key = field("API key", s.key, "required", secret = true)
        model = field("Model", s.model, "model id, required")
        checkModel = field("Checker model (optional, a faster one for the final check)", s.checkModel, "same as the model")
        jevKey = field("TypeSafe Jev key (optional, checks first)", s.jevKey, "none", secret = true)
        elevenKey = field("ElevenLabs key (optional: Scribe listens, Flash speaks)", s.elevenKey, "none: use the phone's own speech", secret = true)
        speak = CheckBox(this).apply { text = "Speak the acknowledgement and the result"; isChecked = s.speak }
        form.addView(speak)
        status = TextView(this).apply { setPadding(0, pad / 2, 0, pad / 2); setTextIsSelectable(true) }
        form.addView(LinearLayout(this).apply {
            addView(Button(this@SettingsActivity).apply { text = "Save"; isAllCaps = false; setOnClickListener { save(); finish() } })
            addView(Button(this@SettingsActivity).apply { text = "Save and test the model"; isAllCaps = false; setOnClickListener { test() } })
        })
        form.addView(status)
        actionBar?.hide()
        setContentView(ScrollView(this).apply { fitsSystemWindows = true; addView(form) })
    }

    private fun read() = store.load().copy(
        api = if (api.checkedRadioButtonId == ID_OPENAI) "openai" else "anthropic",
        baseUrl = baseUrl.text.toString().trim(),
        key = key.text.toString().trim(),
        model = model.text.toString().trim(),
        checkModel = checkModel.text.toString().trim(),
        jevKey = jevKey.text.toString().trim(),
        elevenKey = elevenKey.text.toString().trim(),
        speak = speak.isChecked,
    )

    private fun save(): AppSettings = read().also { store.save(it) }

    /** One tiny model call through the Rust core, the same client a task uses. */
    private fun test() {
        val s = save()
        status.text = "Asking ${s.model}…"
        thread {
            val request = JSONObject().put("op", "test_model").put("settings", s.forCore())
            val reply = runCatching { JSONObject(Core.nativeRun(AndroidHost.shared, request.toString())) }.getOrNull()
            val text = when {
                reply == null -> "The core failed."
                reply.optBoolean("ok") -> "Works: the model answered in ${reply.optLong("ms")} ms."
                else -> "Failed: ${reply.optString("error")}"
            }
            runOnUiThread { status.text = text }
        }
    }

    private companion object {
        const val ID_ANTHROPIC = 1
        const val ID_OPENAI = 2
    }
}
