package dev.parachute.android.assist

/**
 * Tells Parachute's own voice, picked up by the microphone, from the user's. While a line is spoken the session
 * keeps listening (so the user can cut in); what the recognizer returns may be that very line.
 */
object Echo {
    private fun words(s: String) = s.lowercase().split(Regex("[^\\p{L}\\p{N}']+")).filter { it.isNotBlank() }

    /** True when most of [heard] is made of the words of [spoken]. Empty [spoken] is never an echo. */
    fun isEcho(heard: String, spoken: String): Boolean {
        val h = words(heard)
        val s = words(spoken).toSet()
        if (h.isEmpty() || s.isEmpty()) return false
        val shared = h.count { it in s }
        return shared * 10 >= h.size * 7
    }
}
