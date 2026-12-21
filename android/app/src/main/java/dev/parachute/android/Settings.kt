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
) {
    val ready: Boolean get() = key.isNotBlank() && model.isNotBlank()

    /** The part the Rust core needs for one task. */
    fun forCore(): JSONObject = JSONObject()
        .put("api", api).put("base_url", baseUrl).put("key", key).put("model", model)
        .put("check_model", checkModel).put("jev_key", jevKey)

    override fun toString(): String =
        "AppSettings(api=$api, baseUrl=$baseUrl, model=$model, checkModel=$checkModel, key=${mask(key)}, " +
            "jev=${mask(jevKey)}, eleven=${mask(elevenKey)}, speak=$speak)"

    companion object {
        const val DEFAULT_VOICE = "JBFqnCBsd6RMkjVDRZzb"
        private fun mask(s: String) = if (s.isBlank()) "unset" else "set"
    }
}

/**
 * Settings on disk. Plain values go to SharedPreferences as they are; the three keys are sealed with an
 * AES-256-GCM key that never leaves the Android Keystore ([KeystoreSecretBox]), so a copy of the file is useless.
 */
class SettingsStore(context: Context, private val box: SecretBox = KeystoreSecretBox()) {
    private val prefs = context.applicationContext.getSharedPreferences("settings", Context.MODE_PRIVATE)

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
    )

    fun save(s: AppSettings) {
        prefs.edit()
            .putString("api", if (s.api == "openai") "openai" else "anthropic")
            .putString("base_url", s.baseUrl.trim())
            .putString("model", s.model.trim())
            .putString("check_model", s.checkModel.trim())
            .putString("eleven_voice", s.elevenVoice.trim())
            .putBoolean("speak", s.speak)
            .putString("key", seal(s.key))
            .putString("jev_key", seal(s.jevKey))
            .putString("eleven_key", seal(s.elevenKey))
            .apply()
    }

    private fun seal(plain: String): String = plain.trim().let { if (it.isEmpty()) "" else box.seal(it) }

    /** A value that cannot be opened (the Keystore key was reset) reads as unset; the user enters it again. */
    private fun secret(name: String): String =
        prefs.getString(name, null)?.takeIf { it.isNotEmpty() }?.let { box.open(it) } ?: ""
}
