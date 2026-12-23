package dev.parachute.android.app

import android.content.Context
import android.os.Build
import android.os.SystemClock
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import dev.parachute.android.AppSettings
import dev.parachute.android.AndroidHost
import dev.parachute.android.Core
import dev.parachute.android.voice.SpeechServer
import org.json.JSONObject
import java.net.HttpURLConnection
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The checks behind the setup screen ([SetupForm]): the provider's model list, the default model, and one test
 * per section. No views here. Every sentence is the same as in the desktop's Settings window. Keys are never
 * logged. The network calls block: call them off the main thread.
 */
object SetupCheck {
    const val ANTHROPIC_URL = "https://api.anthropic.com"
    const val OPENAI_URL = "https://api.openai.com/v1"

    /** The three providers of the picker. "other" is any OpenAI-compatible server and has no address of its own. */
    val PROVIDERS = listOf("anthropic" to "Anthropic", "openai" to "OpenAI", "other" to "Other (OpenAI-compatible)")

    fun defaultAddress(provider: String): String = when (provider) { "anthropic" -> ANTHROPIC_URL; "openai" -> OPENAI_URL; else -> "" }

    /** The picker's provider for saved settings: "openai" with an address that is not OpenAI's own is "other". */
    fun providerOf(s: AppSettings): String = when {
        s.api != "openai" -> "anthropic"
        s.baseUrl.isBlank() || "api.openai.com" in s.baseUrl -> "openai"
        else -> "other"
    }

    /** What is saved as the address: nothing for the provider's own, else the address without a trailing slash. */
    fun savedAddress(provider: String, address: String): String {
        val a = address.trim().trimEnd('/')
        if (a == defaultAddress(provider).trimEnd('/')) return ""
        // The core adds /v1 to an Anthropic address itself.
        return if (provider == "anthropic") a.removeSuffix("/v1") else a
    }

    /** Where the model list is: `{address}/v1/models` for every provider. */
    fun modelsUrl(provider: String, address: String): String {
        val a = address.trim().trimEnd('/').ifEmpty { defaultAddress(provider) }
        // With or without the /v1, like the core, so the list and the tasks always use the same address.
        return a.removeSuffix("/v1") + "/v1/models"
    }

    /** The result of a check: [ok] true = tick, false = a plain fix, null = a note without a claim. */
    data class Result(val ok: Boolean?, val line: String)

    /** The model list, or the plain fix when it could not be read. */
    data class Models(val ids: List<String>, val fix: String? = null, val ms: Long = 0)

    const val FIX_KEY = "The key was refused. Check that you pasted the whole key."
    const val FIX_ADDRESS = "No model list at this address. Check the address."
    const val FIX_NETWORK = "No answer from this address. Check the address and your connection."
    const val FIX_NO_KEY = "Paste your key first."
    const val FIX_NO_ADDRESS = "Enter the address first."
    const val FIX_HTTP = "http:// works only on your own network. Use https:// for this address."
    const val FIX_SCHEME = "Start the address with https:// (or http:// on your own network)."
    const val OTHER_KEY = "Paste the key for this provider. To use the key above, press Save and test."
    private const val PUBLIC_HTTP = -1

    private val NOT_CHAT = listOf("embed", "tts", "whisper", "audio", "image", "moderation", "realtime", "transcribe")
    private val PREFERRED = listOf("claude-sonnet", "claude-opus", "claude-haiku", "gpt-6.1-terra", "gpt-6", "gpt-5", "gpt-4.1", "gpt-4o")

    /** The models that can plan a task (no speech, image or embedding models), in the server's order. */
    fun chatModels(ids: List<String>): List<String> = ids.filter { id -> NOT_CHAT.none { it in id.lowercase() } }

    /**
     * The model to select from a list: the current one when the list has it; else the newest id (the plain name
     * before its variants) that contains, in this order, claude-sonnet, claude-opus, claude-haiku, gpt-6.1-terra,
     * gpt-6, gpt-5, gpt-4.1, gpt-4o; else the first id. Ids of speech, image and embedding models are never picked. Empty for an empty list.
     */
    fun pickDefault(current: String, ids: List<String>): String {
        if (current.isNotBlank() && current in ids) return current
        val chat = chatModels(ids)
        for (want in PREFERRED) {
            val newestFirst = Comparator<String> { a, b -> compareVersions(version(b.lowercase(), want), version(a.lowercase(), want)) }
            chat.filter { want in it.lowercase() }.sortedWith(newestFirst.thenBy { it.length }).firstOrNull()?.let { return it }
        }
        return chat.firstOrNull() ?: ""
    }

    /** The version after the family's name: [4, 5] for claude-sonnet-4-5-20250929. Four digits or more are a date. */
    private fun version(id: String, family: String): List<Int> = id.substringAfter(family, "")
        .split('-', '.', '@', ':', '_').dropWhile { it.isEmpty() }
        .takeWhile { it.length in 1..3 && it.all { c -> c in '0'..'9' } }.map { it.toInt() }

    private fun compareVersions(a: List<Int>, b: List<Int>): Int {
        for (i in 0 until minOf(a.size, b.size)) if (a[i] != b[i]) return a[i].compareTo(b[i])
        return a.size.compareTo(b.size)
    }

    /** The ids in a `/models` answer (`{"data":[{"id":"..."}]}`), in the server's order. */
    fun parseModels(body: String): List<String> = runCatching {
        val data = JSONObject(body).optJSONArray("data") ?: return emptyList()
        (0 until data.length()).mapNotNull { data.optJSONObject(it)?.optString("id")?.takeIf { id -> id.isNotBlank() } }
    }.getOrDefault(emptyList())

    /** The plain fix for an HTTP status of a list call; null when it worked. 0 = no answer at all, -1 = plain http to a public host. */
    fun fixFor(status: Int): String? = when (status) {
        in 200..299 -> null
        401, 403 -> FIX_KEY
        0 -> FIX_NETWORK
        PUBLIC_HTTP -> FIX_HTTP
        else -> FIX_ADDRESS
    }

    fun hasScheme(address: String): Boolean = address.trim().lowercase().let { it.startsWith("https://") || it.startsWith("http://") }

    fun fetchModels(provider: String, address: String, key: String): Models {
        if (address.isNotBlank() && !hasScheme(address)) return Models(emptyList(), FIX_SCHEME)
        if (provider == "other" && address.isBlank()) return Models(emptyList(), FIX_NO_ADDRESS)
        val headers = when {
            provider == "anthropic" -> mapOf("x-api-key" to key, "anthropic-version" to "2023-06-01")
            key.isNotEmpty() -> mapOf("Authorization" to "Bearer $key")
            else -> emptyMap()
        }
        val started = SystemClock.uptimeMillis()
        val (status, body) = get(modelsUrl(provider, address), headers)
        val ms = SystemClock.uptimeMillis() - started
        fixFor(status)?.let { return Models(emptyList(), it, ms) }
        val ids = parseModels(body)
        return Models(ids, if (ids.isEmpty()) FIX_ADDRESS else null, ms)
    }

    /** A GET: the status (0 when nothing answered) and the body. */
    fun get(url: String, headers: Map<String, String>): Pair<Int, String> {
        var c: HttpURLConnection? = null
        return try {
            c = OwnNetwork.open(url).apply {
                connectTimeout = 8_000
                readTimeout = 8_000
                for ((k, v) in headers) setRequestProperty(k, v)
            }
            val code = c.responseCode
            code to ((if (code in 200..299) c.inputStream else c.errorStream)?.bufferedReader()?.readText() ?: "")
        } catch (e: OwnNetwork.PublicHttp) {
            PUBLIC_HTTP to ""
        } catch (e: Exception) {
            0 to ""
        } finally {
            c?.disconnect()
        }
    }

    // ---- one test per section ----------------------------------------------------------------------------------

    /**
     * The model: one tiny question through the Rust core, the same client a task uses, so a tick means that tasks
     * will work (a model list can be right while the account has no credit).
     */
    fun model(c: Context, s: AppSettings, provider: String): Result {
        if (s.key.isBlank() && provider != "other") return Result(false, FIX_NO_KEY)
        if (provider == "other" && s.baseUrl.isBlank()) return Result(false, FIX_NO_ADDRESS)
        if (s.baseUrl.isNotBlank() && !hasScheme(s.baseUrl)) return Result(false, FIX_SCHEME)
        if (s.model.isBlank()) return Result(false, "Pick a model first.")
        if (!Problems.online(c)) return Result(false, Problems.noNetwork.line)
        val request = JSONObject().put("op", "test_model").put("settings", s.forCore())
        val reply = runCatching { JSONObject(Core.nativeRun(AndroidHost.shared, request.toString())) }.getOrNull() ?: return Result(false, Problems.engine.line)
        if (reply.optBoolean("ok")) return Result(true, "Works · ${s.model} answered in ${reply.optLong("ms")} ms")
        val problem = Problems.of(reply.optString("error"))
        return Result(false, when (problem.kind) {
            Problem.Kind.KEY_REFUSED -> FIX_KEY
            Problem.Kind.NO_NETWORK -> FIX_NETWORK
            Problem.Kind.PLAIN_HTTP -> FIX_HTTP
            // 404: is it the address or the model? The list tells.
            Problem.Kind.MODEL_UNKNOWN -> fetchModels(provider, s.baseUrl, s.key).fix ?: "The provider does not know ${s.model}. Pick a model from the list."
            else -> problem.line
        })
    }

    fun voiceIn(c: Context, s: AppSettings): Result = when (s.voiceIn) {
        "elevenlabs" -> eleven(s.elevenKey)
        "server" -> server(s.speechUrl)
        else -> {
            val onDevice = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(c) }.getOrDefault(false)
            if (onDevice || runCatching { SpeechRecognizer.isRecognitionAvailable(c) }.getOrDefault(false)) Result(true, "Works · speech recognition is on this phone")
            else Result(false, "This phone has no speech recognition. Install Google's speech services or pick another option.")
        }
    }

    fun voiceOut(c: Context, s: AppSettings): Result = when (s.voiceOut) {
        "off" -> Result(null, "Off · answers are shown, not spoken")
        "elevenlabs" -> eleven(s.elevenKey)
        "server" -> server(s.speechUrl)
        else -> if (phoneSpeaks(c)) Result(true, "Works · this phone can speak")
        else Result(false, "This phone has no voice installed. Install a text-to-speech engine or pick another option.")
    }

    /** TypeSafe Jev: one tiny question through the Rust core, the same call a task makes. */
    fun jev(s: AppSettings): Result {
        if (s.jevKey.isBlank()) return Result(null, "Not set · Parachute works without it")
        val request = JSONObject().put("op", "test_jev").put("key", s.jevKey)
        val reply = runCatching { JSONObject(Core.nativeRun(AndroidHost.shared, request.toString())) }.getOrNull() ?: return Result(false, Problems.engine.line)
        if (reply.optBoolean("ok")) return Result(true, "Works · Jev answered in ${reply.optLong("ms")} ms")
        val error = reply.optString("error")
        return Result(false, if ("401" in error || "403" in error) FIX_KEY else "No answer from TypeSafe. Check your connection.")
    }

    private fun eleven(key: String): Result {
        if (key.isBlank()) return Result(false, FIX_NO_KEY)
        val (status, body) = get("https://api.elevenlabs.io/v1/user", mapOf("xi-api-key" to key))
        return when {
            // A key limited to speech may not read the account, but it is a real key.
            status in 200..299 || "missing_permissions" in body -> Result(true, "Works · ElevenLabs accepted the key")
            status == 0 -> Result(false, "No answer from ElevenLabs. Check your connection.")
            else -> Result(false, FIX_KEY)
        }
    }

    private fun server(address: String): Result {
        if (address.isBlank()) return Result(false, FIX_NO_ADDRESS)
        if (!hasScheme(address)) return Result(false, FIX_SCHEME)
        val started = SystemClock.uptimeMillis()
        val status = get(SpeechServer.url(address, "models"), emptyMap()).first
        if (status == PUBLIC_HTTP) return Result(false, FIX_HTTP)
        return if (status in 200..299) Result(true, "Works · speech server answered in ${SystemClock.uptimeMillis() - started} ms")
        else Result(false, "No answer from this address. Check the address and that the speech server is running.")
    }

    /** True when the phone's TextToSpeech engine starts (waits up to 5 s). */
    private fun phoneSpeaks(c: Context): Boolean {
        val done = CountDownLatch(1)
        var ok = false
        val tts = runCatching { TextToSpeech(c.applicationContext) { status -> ok = status == TextToSpeech.SUCCESS; done.countDown() } }.getOrNull() ?: return false
        done.await(5, TimeUnit.SECONDS)
        runCatching { tts.shutdown() }
        return ok
    }
}
