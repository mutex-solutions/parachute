package dev.parachute.android.voice

import org.json.JSONObject
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL

/** ElevenLabs speech over HTTPS: Scribe for speech to text, Flash for text to speech. The key is never logged. */
object ElevenLabs {
    private const val BASE = "https://api.elevenlabs.io/v1"
    const val STT_MODEL = "scribe_v2"
    const val TTS_MODEL = "eleven_flash_v2_5"
    const val TTS_SAMPLE_RATE = 16000

    /** The text of a WAV recording. Throws [IOException] with the status on failure. */
    fun transcribe(key: String, wav: ByteArray): String {
        val boundary = "parachute" + System.nanoTime()
        val c = open("$BASE/speech-to-text", key, "multipart/form-data; boundary=$boundary")
        try {
            c.outputStream.use { out ->
                fun field(head: String) = out.write("--$boundary\r\nContent-Disposition: form-data; $head\r\n\r\n".toByteArray())
                field("name=\"model_id\"")
                out.write("$STT_MODEL\r\n".toByteArray())
                field("name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav")
                out.write(wav)
                out.write("\r\n--$boundary--\r\n".toByteArray())
            }
            return JSONObject(body(c).bufferedReader().readText()).optString("text").trim()
        } finally {
            c.disconnect()
        }
    }

    /**
     * Speaks [text] with [voice]: raw 16 kHz mono 16-bit PCM, handed to [onAudio] chunk by chunk as it arrives,
     * so playback starts before the whole reply is there. [onAudio] returns false to stop.
     */
    fun speak(key: String, voice: String, text: String, onAudio: (ByteArray, Int) -> Boolean) {
        val c = open("$BASE/text-to-speech/$voice/stream?output_format=pcm_$TTS_SAMPLE_RATE", key, "application/json")
        try {
            c.outputStream.use { it.write(JSONObject().put("text", text).put("model_id", TTS_MODEL).toString().toByteArray()) }
            body(c).use { input ->
                val buf = ByteArray(3200)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0 || !onAudio(buf, n)) break
                }
            }
        } finally {
            c.disconnect()
        }
    }

    private fun open(url: String, key: String, contentType: String): HttpURLConnection =
        (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 10_000
            readTimeout = 30_000
            setRequestProperty("xi-api-key", key)
            setRequestProperty("Content-Type", contentType)
        }

    private fun body(c: HttpURLConnection): InputStream {
        val code = c.responseCode
        if (code !in 200..299) {
            val why = runCatching { c.errorStream?.bufferedReader()?.readText()?.take(200) }.getOrNull().orEmpty()
            throw IOException("ElevenLabs answered HTTP $code $why")
        }
        return c.inputStream
    }
}
