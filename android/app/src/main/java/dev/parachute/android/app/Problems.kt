package dev.parachute.android.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities

/**
 * A failure as a person should read it: [title] says what is wrong in a few words, [fix] what to do about it, and
 * [where] which screen fixes it (so a button can lead there).
 */
data class Problem(val kind: Kind, val title: String, val fix: String, val where: Where = Where.NONE) {
    enum class Kind { NO_KEY, NO_NETWORK, KEY_REFUSED, MODEL_UNKNOWN, LIMIT, PROVIDER_DOWN, MODEL_SAID_NO, ACCESS_OFF, PLAIN_HTTP, ENGINE, OTHER }

    /** The screen that fixes the problem. */
    enum class Where { NONE, MODEL, ACCESSIBILITY }

    /** One line for the pill, the notification and a spoken reply. */
    val line: String get() = "$title. $fix"
}

/**
 * The one place that turns the engine's and the provider's error text ("model call failed: HTTP 401: {...}") into
 * a [Problem]. Used by the model test, the task runner, Home and the welcome steps, so the same failure reads the
 * same everywhere.
 */
object Problems {
    val noKey = Problem(Problem.Kind.NO_KEY, "No AI key yet", "Add your key in Settings, then try again.", Problem.Where.MODEL)
    val noNetwork = Problem(Problem.Kind.NO_NETWORK, "No internet connection", "Turn on Wi-Fi or mobile data, then try again.")
    val accessOff = Problem(Problem.Kind.ACCESS_OFF, "Accessibility is off", "Turn on Parachute under Accessibility so it can read and tap the screen.", Problem.Where.ACCESSIBILITY)
    val engine = Problem(Problem.Kind.ENGINE, "The app's engine did not answer", "Close Parachute and open it again. If it stays, reinstall the app.")

    /** The HTTP status in "HTTP 401: …" or "status code 401", if the text has one. */
    private val status = Regex("""(?:http|status(?: code)?)[ :]+(\d{3})""")

    /**
     * What [raw] means. [raw] must be an error text of the engine or the provider (not a task's own result
     * sentence): words like "refused" or "connect" are read as a failure here.
     */
    fun of(raw: String): Problem {
        val e = raw.lowercase()
        fun has(vararg words: String) = words.any { it in e }
        val code = status.find(e)?.groupValues?.get(1)?.toIntOrNull() ?: 0
        return when {
            has("api key and model", "missing key", "no key", "key is empty") -> noKey
            has("accessibility service") -> accessOff
            code == 401 || code == 403 || has("unauthorized", "authentication", "invalid api key", "invalid x-api-key", "incorrect api key", "permission_error") ->
                Problem(Problem.Kind.KEY_REFUSED, "The key was refused", "Check that the key is complete and belongs to this provider.", Problem.Where.MODEL)
            code == 404 || has("not_found", "model not found", "does not exist", "unknown model") ->
                Problem(Problem.Kind.MODEL_UNKNOWN, "The provider does not know this model", "Check the model name in Settings.", Problem.Where.MODEL)
            code == 402 || code == 429 || has("rate limit", "rate_limit", "quota", "credit", "billing") ->
                Problem(Problem.Kind.LIMIT, "The provider said no for now", "Too many requests, or the account has no credit left. Wait a minute or check your plan.")
            has("refusal", "content_filter", "content policy", "safety system") ->
                Problem(Problem.Kind.MODEL_SAID_NO, "The model would not do this", "It declined the request. Say it another way, or ask for something else.")
            has("cleartext", "plain http") ->
                Problem(Problem.Kind.PLAIN_HTTP, "This address is not secure", "http:// works only for a computer on your own network. Use https://.", Problem.Where.MODEL)
            code in 500..599 || has("overloaded") ->
                Problem(Problem.Kind.PROVIDER_DOWN, "The provider has a problem right now", "It is not your phone. Try again in a minute.")
            has("dns", "resolve", "unreachable", "no route", "network", "failed to lookup", "connection reset", "connection refused", "connect error", "connection failed") -> noNetworkOrHost(e)
            has("timed out", "timeout") ->
                Problem(Problem.Kind.NO_NETWORK, "The model took too long to answer", "The connection may be slow. Try again.")
            has("the core failed", "no host", "engine") -> engine
            else -> Problem(Problem.Kind.OTHER, "It did not work", raw.trim().removePrefix("model call failed:").trim().take(140).ifEmpty { "Try again." })
        }
    }

    /** A host that cannot be reached is the network for the provider's own address, and the address for one's own. */
    private fun noNetworkOrHost(e: String): Problem =
        if ("refused" in e || "no route" in e) Problem(Problem.Kind.NO_NETWORK, "Could not reach the model", "Check the address in Settings and that this phone is online.", Problem.Where.MODEL)
        else noNetwork

    /**
     * A problem line ("No internet connection. Turn on Wi-Fi…") as headline and rest, for places with two lines.
     * A message without a short first sentence gets the headline "Something went wrong".
     */
    fun split(message: String): Pair<String, String> {
        val at = message.indexOf(". ")
        return if (at in 3..44) message.substring(0, at) to message.substring(at + 2).trim() else "Something went wrong" to message.trim()
    }

    /** True for a line this object made ([Problem.line]), as stored with a run. */
    fun isLine(text: String): Boolean = titles.any { text.startsWith("$it. ") }

    private val titles = listOf(
        "No AI key yet", "No internet connection", "Accessibility is off", "The app's engine did not answer", "The key was refused",
        "The provider does not know this model", "The provider said no for now", "The model would not do this", "This address is not secure",
        "The provider has a problem right now", "Could not reach the model", "The model took too long to answer", "It did not work",
    )

    /** What a tap on the pill's problem [line] does, in its last words; null when the line is not one of ours. */
    fun tapHint(line: String): String? = when {
        !isLine(line) -> null
        toModel.any { line.startsWith("$it. ") } || line.startsWith("${accessOff.title}. ") -> "Tap to fix it."
        else -> "Tap to ask again."
    }

    /** Titles whose fix is on the Model page of Settings. */
    val toModel = listOf(
        "No AI key yet", "The key was refused", "The provider does not know this model", "This address is not secure",
        "The provider said no for now", "Could not reach the model",
    )

    /** True for an error text of the engine or the provider, as opposed to a task's own result sentence. */
    fun technical(text: String): Boolean = text.lowercase().let { "model call failed" in it || "the core failed" in it || status.containsMatchIn(it) }

    /** True when the phone has a network that reaches the internet, or one of its own (a model on the home network). */
    fun online(c: Context): Boolean {
        val cm = c.getSystemService(ConnectivityManager::class.java) ?: return true
        val caps = cm.getNetworkCapabilities(cm.activeNetwork ?: return false) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) || caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) || caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
    }

    /** True for a model that runs on the phone itself (http://localhost:…, 127.0.0.1, [::1]): it needs no network. */
    fun onThisPhone(baseUrl: String): Boolean {
        val host = runCatching { java.net.URI(baseUrl.trim()).host }.getOrNull()?.lowercase() ?: return false
        return host == "localhost" || host == "[::1]" || Regex("127(\\.\\d{1,3}){3}").matches(host)
    }

    /**
     * The last failure that stands in the way of every task (the key was refused, no connection…), kept until a task
     * or a model test works again, so Home can say it and lead to the fix. Null when there is none.
     */
    fun last(c: Context): Problem? =
        c.getSharedPreferences("app", Context.MODE_PRIVATE).getString("problem", null)?.let { of(it) }

    /** Remembers [raw] (an engine or provider error) as the standing problem, or forgets it with null. */
    fun remember(c: Context, raw: String?) {
        c.getSharedPreferences("app", Context.MODE_PRIVATE).edit().apply { if (raw == null) remove("problem") else putString("problem", raw.take(400)) }.apply()
    }

    /** The provider a pasted key belongs to, when its shape tells: "anthropic", "openai", or null. */
    fun providerOf(key: String): String? = key.trim().let {
        when {
            // A real key is long; a short one is a gateway's own token and says nothing about the provider.
            it.length < 20 -> null
            it.startsWith("sk-ant-") -> "anthropic"
            it.startsWith("sk-") -> "openai"
            else -> null
        }
    }

    /** A sensible model to start with for [api], so a new user only needs the key. */
    fun defaultModel(api: String): String = if (api == "openai") "gpt-6.1-terra" else "claude-sonnet-5-6"
}
