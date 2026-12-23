package dev.parachute.android

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.SystemClock
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.util.Log
import dev.parachute.android.voice.ElevenLabs
import dev.parachute.android.voice.SpeechServer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * Speaks short lines: the acknowledgement and the result. With ElevenLabs or your own speech server chosen as
 * the voice it streams their audio; otherwise, or when that fails, it uses the phone's own TextToSpeech. A new line replaces the one being spoken.
 * Every [say] reports when its first audio started (uptime milliseconds), which is what the latency log needs.
 */
object Speaker {
    private const val TAG = "ParachuteSpeaker"

    /** Added to the end of a streamed line, for what the phone's mixer and loudspeaker still hold. */
    private const val TAIL_MS = 120L
    private var tts: TextToSpeech? = null
    private var ready = false
    private var pending: Pair<String, (Long) -> Unit>? = null
    private val started = ConcurrentHashMap<String, (Long) -> Unit>()
    private val utterance = AtomicInteger()

    /** The id of the newest system utterance; an older one ending must not clear [speaking]. */
    @Volatile private var current: String? = null

    /** Bumped by every [say] and [stop]; a stream that sees another number stops playing. */
    private val turn = AtomicInteger()

    /** The line being spoken now, or null. The assistant session uses it for barge-in and to ignore its own echo. */
    @Volatile var speaking: String? = null
        private set

    /** The last line spoken and when it ended (uptime ms), for the echo check just after it. */
    @Volatile var lastSaid: String = ""
        private set
    @Volatile var lastSaidEndedAt: Long = 0
        private set

    private fun ended(text: String) {
        if (speaking == text) speaking = null
        lastSaidEndedAt = SystemClock.uptimeMillis()
    }

    /** Starts the phone's speech engine ahead of the first line, so that line does not wait for it. */
    @Synchronized
    fun warm(context: Context) {
        if (tts != null) return
        early = null
        val engine = TextToSpeech(context.applicationContext) { status -> onInit(status) }
        // Without any engine on the phone the answer comes from inside the constructor, before there is an instance.
        val status = early
        if (status != null && status != TextToSpeech.SUCCESS) { engine.shutdown(); return }
        tts = engine
        if (status != null) onInit(status)
    }

    /** What the engine answered while it was still being made ([warm]). */
    private var early: Int? = null

    fun say(context: Context, text: String, settings: AppSettings, onFirstAudio: (Long) -> Unit = {}) {
        val mine = turn.incrementAndGet()
        synchronized(this) { tts?.stop() }
        speaking = text
        lastSaid = text
        if (!settings.speaksWithEleven && !settings.speaksWithServer) {
            system(context, text, onFirstAudio)
            return
        }
        thread(name = "parachute-speak") {
            try {
                stream(settings, text, mine, onFirstAudio)
                if (turn.get() == mine) ended(text)
            } catch (e: Exception) {
                Log.w(TAG, "network speech failed (${e.javaClass.simpleName}); using the phone's voice")
                if (turn.get() == mine) system(context, text, onFirstAudio)
            }
        }
    }

    fun stop() {
        turn.incrementAndGet()
        speaking?.let { ended(it) }
        synchronized(this) {
            pending = null
            started.clear()
            tts?.stop()
        }
    }

    private fun stream(settings: AppSettings, text: String, mine: Int, onFirstAudio: (Long) -> Unit) {
        val server = settings.speaksWithServer
        val rate = if (server) SpeechServer.TTS_SAMPLE_RATE else ElevenLabs.TTS_SAMPLE_RATE
        val track = AudioTrack.Builder()
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
            .setBufferSizeInBytes(maxOf(AudioTrack.getMinBufferSize(rate, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT), rate))
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()
        try {
            var first = true
            var frames = 0L
            var playingSince = 0L
            // A chunk can end in the middle of a 16-bit sample; the odd byte waits for the next chunk.
            var carry: Byte? = null
            val play = { buf: ByteArray, n: Int ->
                if (turn.get() != mine) false else {
                var data = buf
                var len = n
                carry?.let { c -> data = ByteArray(n + 1).also { it[0] = c; System.arraycopy(buf, 0, it, 1, n) }; len = n + 1 }
                carry = if (len % 2 == 1) data[len - 1] else null
                len -= len % 2
                if (first && len > 0) {
                    first = false
                    track.play()
                    playingSince = SystemClock.uptimeMillis()
                    onFirstAudio(SystemClock.uptimeMillis())
                }
                track.write(data, 0, len)
                frames += len / 2
                true
                }
            }
            if (server) SpeechServer.speak(settings.speechUrl, text, play) else ElevenLabs.speak(settings.elevenKey, settings.elevenVoice, text, play)
            // Let the buffered tail play out unless a newer line took over.
            if (turn.get() == mine && !first) {
                // stop() plays what is buffered, but at once reads as stopped, at position 0: work out before it how
                // long the rest takes, by the position and by the clock.
                val left = maxOf(frames - track.playbackHeadPosition, frames - (SystemClock.uptimeMillis() - playingSince) * rate / 1000)
                track.stop()
                val end = SystemClock.uptimeMillis() + (left * 1000 / rate).coerceIn(0, 15_000) + TAIL_MS
                while (turn.get() == mine && SystemClock.uptimeMillis() < end) Thread.sleep(20)
            }
            if (first) throw java.io.IOException("no audio")
        } finally {
            runCatching { track.pause(); track.flush() }
            track.release()
        }
    }

    @Synchronized
    private fun system(context: Context, text: String, onFirstAudio: (Long) -> Unit) {
        val engine = tts
        if (engine == null || !ready) {
            pending = text to onFirstAudio
            warm(context)
            return
        }
        speak(engine, text, onFirstAudio)
    }

    private fun speak(engine: TextToSpeech, text: String, onFirstAudio: (Long) -> Unit) {
        val id = "parachute-${utterance.incrementAndGet()}"
        started.clear() // A new line replaces the others.
        started[id] = onFirstAudio
        current = id
        if (engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, id) == TextToSpeech.ERROR) {
            Log.w(TAG, "the phone's voice refused a line")
            started.remove(id)
            ended(text)
        }
    }

    @Synchronized
    private fun onInit(status: Int) {
        val engine = tts
        if (engine == null) early = status
        if (status != TextToSpeech.SUCCESS) {
            Log.w(TAG, "text-to-speech unavailable ($status)")
            engine?.shutdown()
            tts = null
            ready = false
            pending?.let { ended(it.first) }
            pending = null
            return
        }
        if (engine == null) return
        ready = true
        engine.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(utteranceId: String?) {
                started.remove(utteranceId)?.invoke(SystemClock.uptimeMillis())
            }
            override fun onStop(utteranceId: String?, interrupted: Boolean) { started.remove(utteranceId) }
            override fun onDone(utteranceId: String?) { started.remove(utteranceId); if (utteranceId == current) speaking?.let { ended(it) } }
            @Deprecated("Deprecated in Java")
            override fun onError(utteranceId: String?) { started.remove(utteranceId); if (utteranceId == current) speaking?.let { ended(it) } }
        })
        pending?.let { (text, cb) ->
            pending = null
            speak(engine, text, cb)
        }
    }
}
