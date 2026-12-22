package dev.parachute.android

import android.content.Context
import com.phoneuse.security.KeystoreSecretBox
import com.phoneuse.security.SecretBox
import org.json.JSONObject

/** What the settings screen holds. Keys are never logged; [toString] leaves them out. */
data class AppSettings(
    /** "anthropic" (Messages API) or "openai" (chat completions). */
    val api: String = "anthropic",
    /** Empty means the provider's public endpoint. */
    val baseUrl: String = "",
    val key: String = "",
    val model: String = "",
    /** Optional faster model for the final "is it done?" check. */
    val checkModel: String = "",
    /** Optional TypeSafe Jev key: Jev then checks first. */
    val jevKey: String = "",
    /** Optional ElevenLabs key: speech in and out then use ElevenLabs instead of the phone's own engines. */
    val elevenKey: String = "",
    val elevenVoice: String = DEFAULT_VOICE,
    /** Speak the acknowledgement and the result. */
    val speak: Boolean = true,
    /** How long a pause ends your turn: "patient", "normal" or "fast" ([TurnPreset]). */
    val turn: String = "normal",
    /** Your own silence in milliseconds (300 to 2000) instead of the preset's; 0 = the preset's. */
    val turnMs: Int = 0,
    /** Smart end of turn: a sentence that is clearly unfinished ("open the clock and") waits for the rest. */
    val smartTurn: Boolean = true,
    /** After a task, keep listening for the next request without a tap. */
    val keepListening: Boolean = true,
    /** Talking while Parachute speaks stops its speech. */
    val bargeIn: Boolean = true,
    /** Plan-check mode: say the plan and wait for yes before acting. */
    val planCheck: Boolean = false,
    /** "system", "light" or "dark". */
    val theme: String = "system",
    /** Calm the smoky gradient and the glow (also on when the phone's "Remove animations" is on). */
    val reduceMotion: Boolean = false,
) {
    /** The silence that ends a turn: your own value, else the preset's. */
    val endSilenceMs: Int get() = if (turnMs > 0) turnMs else TurnPreset.of(turn).endSilenceMs

    val ready: Boolean get() = key.isNotBlank() && model.isNotBlank()

    /** The part the Rust core needs for one task. */
    fun forCore(): JSONObject = JSONObject()
        .put("api", api).put("base_url", baseUrl).put("key", key).put("model", model)
        .put("check_model", checkModel).put("jev_key", jevKey).put("plan_check", planCheck)

    override fun toString(): String =
        "AppSettings(api=$api, baseUrl=$baseUrl, model=$model, checkModel=$checkModel, key=${mask(key)}, " +
            "jev=${mask(jevKey)}, eleven=${mask(elevenKey)}, speak=$speak)"

    companion object {
        const val DEFAULT_VOICE = "JBFqnCBsd6RMkjVDRZzb"
        private fun mask(s: String) = if (s.isBlank()) "unset" else "set"
    }
}

/**
 * Turn detection presets: how much silence ends the user's turn. The same three names as on the desktop.
 * [endSilenceMs] is used by our own recorder ([dev.parachute.android.voice.Capture]) and passed as a hint to the
 * phone's recognizer.
 */
enum class TurnPreset(val id: String, val label: String, val endSilenceMs: Int) {
    PATIENT("patient", "Patient", 1000),
    NORMAL("normal", "Normal", 600),
    FAST("fast", "Fast", 400);

    companion object {
        fun of(id: String?): TurnPreset = values().firstOrNull { it.id == id } ?: NORMAL
    }
}

/**
 * Settings on disk. Plain values go to SharedPreferences as they are; the three keys are sealed with an
 * AES-256-GCM key that never leaves the Android Keystore ([KeystoreSecretBox]), so a copy of the file is useless.
 */
class SettingsStore(context: Context, private val box: SecretBox = KeystoreSecretBox()) {
    private val app = context.applicationContext
    private val prefs = app.getSharedPreferences("settings", Context.MODE_PRIVATE)

    fun load(): AppSettings = AppSettings(
        api = prefs.getString("api", null) ?: "anthropic",
        baseUrl = prefs.getString("base_url", null) ?: "",
        key = secret("key"),
        model = prefs.getString("model", null) ?: "",
        checkModel = prefs.getString("check_model", null) ?: "",
        jevKey = secret("jev_key"),
        elevenKey = secret("eleven_key"),
        elevenVoice = prefs.getString("eleven_voice", null)?.takeIf { it.isNotBlank() } ?: AppSettings.DEFAULT_VOICE,
        speak = prefs.getBoolean("speak", true),
        turn = TurnPreset.of(prefs.getString("turn", null)).id,
        turnMs = prefs.getInt("turn_ms", 0).let { if (it == 0) 0 else it.coerceIn(300, 2000) },
        smartTurn = prefs.getBoolean("smart_turn", true),
        keepListening = prefs.getBoolean("keep_listening", true),
        bargeIn = prefs.getBoolean("barge_in", true),
        planCheck = prefs.getBoolean("plan_check", false),
        theme = prefs.getString("theme", null)?.takeIf { it in setOf("light", "dark") } ?: "system",
        reduceMotion = prefs.getBoolean("reduce_motion", false),
    )

    /** True once the welcome steps were finished or skipped. */
    var welcomed: Boolean
        get() = prefs.getBoolean("welcomed", false)
        set(v) = prefs.edit().putBoolean("welcomed", v).apply()

    /**
     * True once the model answered a test with the key, model, provider and address as they are saved now. Any
     * change of those four sets it back ([save]).
     */
    var modelTested: Boolean
        get() = prefs.getBoolean("model_tested", false)
        set(v) = prefs.edit().putBoolean("model_tested", v).apply()

    /** Notes the result of a test of [tested]. False, and nothing noted, when the saved model is another one by now. */
    fun markTested(tested: AppSettings, works: Boolean): Boolean {
        val now = load()
        if (now.api != tested.api || now.key != tested.key || now.model != tested.model || now.baseUrl != tested.baseUrl) return false
        modelTested = works
        return true
    }

    /** Saves [s]. False when the Keystore refused a new key: that key keeps its old value, the rest is saved. */
    fun save(s: AppSettings): Boolean {
        val old = load()
        var sealed = true
        fun seal(name: String, before: String, plain: String): String {
            val stored = prefs.getString(name, null).orEmpty()
            val value = plain.trim()
            return when {
                // Unchanged; also a value that cannot be opened right now and so was shown as empty: it is kept.
                value == before -> stored
                value.isEmpty() -> ""
                else -> try { box.seal(value) } catch (_: Exception) { sealed = false; stored }
            }
        }
        val key = seal("key", old.key, s.key)
        val jevKey = seal("jev_key", old.jevKey, s.jevKey)
        val elevenKey = seal("eleven_key", old.elevenKey, s.elevenKey)
        val sameModel = old.api == (if (s.api == "openai") "openai" else "anthropic") && old.key == s.key.trim() && old.model == s.model.trim() && old.baseUrl == s.baseUrl.trim()
        prefs.edit()
            .apply { if (!sameModel) putBoolean("model_tested", false) }
            .also { if (!sameModel) app.getSharedPreferences("app", Context.MODE_PRIVATE).edit().remove("problem").apply() } // A new key: the old failure is history.
            .putString("api", if (s.api == "openai") "openai" else "anthropic")
            .putString("base_url", s.baseUrl.trim())
            .putString("model", s.model.trim())
            .putString("check_model", s.checkModel.trim())
            .putString("eleven_voice", s.elevenVoice.trim())
            .putBoolean("speak", s.speak)
            .putString("turn", TurnPreset.of(s.turn).id)
            .putInt("turn_ms", s.turnMs)
            .putBoolean("smart_turn", s.smartTurn)
            .putBoolean("keep_listening", s.keepListening)
            .putBoolean("barge_in", s.bargeIn)
            .putBoolean("plan_check", s.planCheck)
            .putString("theme", s.theme)
            .putBoolean("reduce_motion", s.reduceMotion)
            .putString("key", key)
            .putString("jev_key", jevKey)
            .putString("eleven_key", elevenKey)
            .apply()
        return sealed
    }

    /** A value that cannot be opened (the Keystore is locked, or its key was reset) reads as unset. */
    private fun secret(name: String): String =
        prefs.getString(name, null)?.takeIf { it.isNotEmpty() }?.let { box.open(it) } ?: ""
}
