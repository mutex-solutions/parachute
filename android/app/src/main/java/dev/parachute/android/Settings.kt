package dev.parachute.android

import android.content.Context
import com.phoneuse.security.KeystoreSecretBox
import com.phoneuse.security.SecretBox
import org.json.JSONObject

/** What the settings screen holds. Keys are never logged; [toString] leaves them out. */
data class AppSettings(
    /** "anthropic" (Messages API) or "openai" (chat completions). */
    val api: String = "anthropic",
    /** Empty means the provider's public address (api.anthropic.com or api.openai.com). */
    val baseUrl: String = "",
    val key: String = "",
    val model: String = "",
    /** Optional faster model for the final "is it done?" check. */
    val checkModel: String = "",
    /** Optional TypeSafe Jev key: Jev then checks first. */
    val jevKey: String = "",
    /** ElevenLabs key, used when [voiceIn] or [voiceOut] is "elevenlabs". */
    val elevenKey: String = "",
    val elevenVoice: String = DEFAULT_VOICE,
    /** Voice in: "phone" (the system's speech recognition), "elevenlabs" or "server" (your own speech server). */
    val voiceIn: String = "phone",
    /** Voice out: "phone" (the system's text-to-speech), "elevenlabs", "server" or "off". */
    val voiceOut: String = "phone",
    /** Address of your own OpenAI-compatible speech server, e.g. http://192.168.1.20:8000/v1. */
    val speechUrl: String = "",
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

    /** Your own OpenAI-compatible server may need no key (Ollama, for example). */
    val keyOptional: Boolean get() = api == "openai" && baseUrl.isNotBlank() && "api.openai.com" !in baseUrl

    val ready: Boolean get() = (key.isNotBlank() || keyOptional) && model.isNotBlank()

    /** Speak the acknowledgement and the result. */
    val speak: Boolean get() = voiceOut != "off"

    /** Hearing really goes through ElevenLabs / your speech server (the choice, and what it needs, is there). */
    val hearsWithEleven: Boolean get() = voiceIn == "elevenlabs" && elevenKey.isNotBlank()
    val hearsWithServer: Boolean get() = voiceIn == "server" && speechUrl.isNotBlank()
    val speaksWithEleven: Boolean get() = voiceOut == "elevenlabs" && elevenKey.isNotBlank()
    val speaksWithServer: Boolean get() = voiceOut == "server" && speechUrl.isNotBlank()

    /** The part the Rust core needs for one task. */
    fun forCore(): JSONObject = JSONObject()
        .put("api", api).put("base_url", baseUrl).put("key", key.ifBlank { if (keyOptional) "none" else "" }).put("model", model)
        .put("check_model", checkModel).put("jev_key", jevKey).put("plan_check", planCheck)

    override fun toString(): String =
        "AppSettings(api=$api, baseUrl=$baseUrl, model=$model, checkModel=$checkModel, key=${mask(key)}, " +
            "jev=${mask(jevKey)}, eleven=${mask(elevenKey)}, voiceIn=$voiceIn, voiceOut=$voiceOut)"

    companion object {
        const val DEFAULT_VOICE = "JBFqnCBsd6RMkjVDRZzb"
        val VOICE_IN = setOf("phone", "elevenlabs", "server")
        val VOICE_OUT = setOf("phone", "elevenlabs", "server", "off")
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

    fun load(): AppSettings {
        // Settings saved before 0.3.1 had no voice choice: an ElevenLabs key meant ElevenLabs, "speak" off meant silent.
        val eleven = secret("eleven_key")
        val voiceIn = prefs.getString("voice_in", null)?.takeIf { it in AppSettings.VOICE_IN } ?: if (eleven.isNotBlank()) "elevenlabs" else "phone"
        val voiceOut = prefs.getString("voice_out", null)?.takeIf { it in AppSettings.VOICE_OUT }
            ?: if (!prefs.getBoolean("speak", true)) "off" else if (eleven.isNotBlank()) "elevenlabs" else "phone"
        return load(eleven, voiceIn, voiceOut)
    }

    private fun load(eleven: String, voiceIn: String, voiceOut: String): AppSettings = AppSettings(
        api = prefs.getString("api", null) ?: "anthropic",
        baseUrl = prefs.getString("base_url", null) ?: "",
        key = secret("key"),
        model = prefs.getString("model", null) ?: "",
        checkModel = prefs.getString("check_model", null) ?: "",
        jevKey = secret("jev_key"),
        elevenKey = eleven,
        voiceIn = voiceIn,
        voiceOut = voiceOut,
        speechUrl = prefs.getString("speech_url", null) ?: "",
        elevenVoice = prefs.getString("eleven_voice", null)?.takeIf { it.isNotBlank() } ?: AppSettings.DEFAULT_VOICE,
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

    /** True while the saved key belongs to the provider chosen before this one (see SetupForm). */
    var foreignKey: Boolean
        get() = prefs.getBoolean("foreign_key", false)
        set(v) = prefs.edit().putBoolean("foreign_key", v).apply()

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
            .putString("voice_in", s.voiceIn.takeIf { it in AppSettings.VOICE_IN } ?: "phone")
            .putString("voice_out", s.voiceOut.takeIf { it in AppSettings.VOICE_OUT } ?: "phone")
            .putString("speech_url", s.speechUrl.trim().trimEnd('/'))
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
