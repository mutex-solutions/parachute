package dev.parachute.android.voice

import dev.parachute.android.app.OwnNetwork
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection

/**
 * Your own OpenAI-compatible speech server (speaches, for example) at an address like
 * `http://192.168.1.20:8000/v1`: `audio/transcriptions` for speech to text, `audio/speech` for text to speech.
 * The same two calls the desktop makes for `voice.stt = "local"`.
 */
object SpeechServer {
    const val STT_MODEL = "whisper-1"
    const val TTS_MODEL = "tts-1"
    const val TTS_VOICE = "alloy"
    const val TTS_SAMPLE_RATE = 24000

    /** The address of a call. [base] may come with or without its /v1. */
    fun url(base: String, call: String): String = base.trim().trimEnd('/').removeSuffix("/v1") + "/v1/" + call

    /** The text of a WAV recording. Throws [IOException] with the status on failure. */
    fun transcribe(base: String, wav: ByteArray): String {
        val boundary = "parachute" + System.nanoTime()
        val c = open(url(base, "audio/transcriptions"), "multipart/form-data; boundary=$boundary")
        try {
            c.outputStream.use { out ->
                fun field(head: String) = out.write("--$boundary\r\nContent-Disposition: form-data; $head\r\n\r\n".toByteArray())
                field("name=\"model\"")
                out.write("$STT_MODEL\r\n".toByteArray())
                field("name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav")
                out.write(wav)
                out.write("\r\n--$boundary--\r\n".toByteArray())
            }
            check(c)
            return JSONObject(c.inputStream.bufferedReader().readText()).optString("text").trim()
        } finally {
            c.disconnect()
        }
    }

    /** Speaks [text]: raw 24 kHz mono 16-bit PCM handed to [onAudio] as it arrives. [onAudio] returns false to stop. */
    fun speak(base: String, text: String, onAudio: (ByteArray, Int) -> Boolean) {
        val c = open(url(base, "audio/speech"), "application/json")
        try {
            c.outputStream.use {
                it.write(JSONObject().put("model", TTS_MODEL).put("voice", TTS_VOICE).put("input", text).put("response_format", "pcm").toString().toByteArray())
            }
            check(c)
            c.inputStream.use { input ->
                val buf = ByteArray(4800)
                while (true) {
                    val n = input.read(buf)
                    if (n < 0 || !onAudio(buf, n)) break
                }
            }
        } finally {
            c.disconnect()
        }
    }

    private fun open(url: String, contentType: String): HttpURLConnection =
        OwnNetwork.open(url).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 10_000
            readTimeout = 30_000
            setRequestProperty("Content-Type", contentType)
        }

    private fun check(c: HttpURLConnection) {
        val code = c.responseCode
        if (code !in 200..299) throw IOException("The speech server answered HTTP $code")
    }
}
