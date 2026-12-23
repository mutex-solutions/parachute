package dev.parachute.android.voice

import android.content.Context
import android.content.Intent
import android.media.AudioFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.util.Log
import dev.parachute.android.AppSettings
import dev.parachute.android.Diag
import dev.parachute.android.VoiceTiming
import java.io.File
import java.util.Locale
import kotlin.concurrent.thread

/**
 * One spoken task: opens the microphone, shows what is heard, and returns the text with its timing.
 *
 * Two engines. With an ElevenLabs key: our own recording ([Capture]) sent to Scribe. Otherwise Android's
 * SpeechRecognizer without the system dialog, on-device when the phone offers it, else the default recognition
 * service; partial results arrive live. The recognizer flow (prefer on-device, fall back when its language is
 * missing, never trust a missing final callback) follows OpenPhoneUse's VoiceRecognizer.kt (MIT) and Mika's
 * SystemSpeech.kt (Apache-2.0); see NOTICE.
 *
 * Main thread only. [testAudio] replaces the microphone with a WAV file, for devices without one.
 */
class VoiceInput(
    private val context: Context,
    private val onState: (State, String) -> Unit,
    private val onText: (String, VoiceTiming) -> Unit,
    /** The live microphone level, 0..1, a few times a second while listening. */
    private val onLevel: (Float) -> Unit = {},
) {
    enum class State { IDLE, LISTENING, TRANSCRIBING, ERROR }

    private val main = Handler(Looper.getMainLooper())
    private var recognizer: SpeechRecognizer? = null
    private var capture: Capture? = null
    private var testPipe: ParcelFileDescriptor? = null

    /** Audio on its way into the recognizer from here, with its raw [loudness]. */
    private class Feed {
        /** False once the recognizer has heard the end, or nobody listens any more: the microphone closes. */
        @Volatile var on = true
        val loudness = Loudness()
    }
    private var feed: Feed? = null

    /** This phone cannot give the recognizer our recording: it opens the microphone itself from then on. */
    @Volatile private var ownMicFailed = false
    private var session = 0
    var listening = false
        private set

    /** Someone has begun to speak since [start]. */
    var speech = false
        private set

    private var finalWaitMs = FINAL_WAIT_MS

    /** Silence that ends the turn, from the turn detection preset. */
    private var endSilenceMs = Capture.END_SILENCE_MS

    /** [answer]: the words may allow something, so the recognizer gets longer to send its final text. */
    fun start(settings: AppSettings, testAudio: File? = null, answer: Boolean = false) {
        cancel()
        finalWaitMs = if (answer) ANSWER_FINAL_WAIT_MS else FINAL_WAIT_MS
        endSilenceMs = settings.endSilenceMs
        val id = ++session
        listening = true
        speech = false
        onState(State.LISTENING, "Listening…")
        if (settings.hearsWithEleven) {
            scribe(id, "elevenlabs ${ElevenLabs.STT_MODEL}", testAudio) { wav -> ElevenLabs.transcribe(settings.elevenKey, wav) }
        } else if (settings.hearsWithServer) {
            scribe(id, "speech server", testAudio) { wav -> SpeechServer.transcribe(settings.speechUrl, wav) }
        } else {
            val onDevice = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(context) }.getOrDefault(false)
            system(id, onDevice, testAudio, answer)
        }
    }

    /** Done talking: use what was heard so far. */
    fun stop() {
        capture?.finish()
        recognizer?.stopListening()
    }

    fun cancel() {
        session++
        listening = false
        main.removeCallbacksAndMessages(null)
        capture?.finish()
        capture = null
        recognizer?.let { r -> runCatching { r.cancel(); r.destroy() } }
        recognizer = null
        feed?.on = false
        feed = null
        testPipe?.let { runCatching { it.close() } }
        testPipe = null
    }

    private fun fail(id: Int, why: String) {
        if (id != session) return
        cancel()
        onState(State.ERROR, why)
    }

    private fun deliver(id: Int, text: String, timing: VoiceTiming) {
        if (id != session) return
        cancel()
        if (text.isBlank()) {
            onState(State.ERROR, "Didn't catch that. Try again.")
        } else {
            onState(State.IDLE, text)
            onText(text, timing)
        }
    }

    // ---- ElevenLabs Scribe -------------------------------------------------------------------------------------

    /** Our own recording, then [transcribe] (ElevenLabs Scribe or your own speech server) turns the WAV into text. */
    private fun scribe(id: Int, engine: String, testAudio: File?, transcribe: (ByteArray) -> String) {
        thread(name = "parachute-listen") {
            try {
                val c = Capture(if (testAudio != null) FileSource(testAudio) else MicSource(), endSilenceMs)
                main.post { if (id == session) capture = c else c.finish() }
                var frames = 0
                val heard = c.record(
                    onSpeech = { main.post { if (id == session) onState(State.LISTENING, "…") } },
                    // Every third 20 ms frame is enough for a level meter.
                    onLevel = { level -> if (frames++ % 3 == 0) main.post { if (id == session) onLevel(level) } },
                )
                if (id != session) return@thread
                if (heard == null) {
                    main.post { fail(id, "Didn't hear anything. Try again.") }
                    return@thread
                }
                main.post { if (id == session) onState(State.TRANSCRIBING, "Transcribing…") }
                val text = transcribe(heard.wav)
                val timing = VoiceTiming(engine, heard.lastVoiceAt, heard.endpointAt, SystemClock.uptimeMillis(), if (heard.loud) "" else "faint")
                main.post { deliver(id, text, timing) }
            } catch (e: Exception) {
                Log.w(TAG, "scribe failed: ${e.javaClass.simpleName}")
                main.post { fail(id, e.message?.take(120) ?: "Voice input failed.") }
            }
        }
    }

    // ---- Android SpeechRecognizer ------------------------------------------------------------------------------

    /**
     * [answer]: a yes may allow something, so its loudness is measured. The recognizer's own numbers do not tell (see
     * [Loudness]): the on-device one gets our recording instead of opening the microphone. Where that is not possible
     * (before Android 13, or the default service) its level is all there is.
     */
    private fun system(id: Int, onDevice: Boolean, testAudio: File?, answer: Boolean) {
        if (!onDevice && !SpeechRecognizer.isRecognitionAvailable(context)) {
            fail(id, "Voice input isn't available on this device. Add an ElevenLabs key in Settings.")
            return
        }
        val r = try {
            if (onDevice && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
            else SpeechRecognizer.createSpeechRecognizer(context)
        } catch (e: RuntimeException) {
            if (onDevice) system(id, false, testAudio, answer) else fail(id, "Voice input could not start.")
            return
        }
        recognizer = r
        val engine = if (onDevice) "android on-device" else "android default"
        // Language and region only: recognizers reject script tags such as zh-Hans-CN.
        val locale = Locale.getDefault().let { Locale(it.language, it.country).toLanguageTag() }
        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE, locale)
            .putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, context.packageName)
            // Hints only: recognizers are free to ignore them (Google's on-device one honours them in part).
            .putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_COMPLETE_SILENCE_LENGTH_MILLIS, endSilenceMs.toLong())
            .putExtra(RecognizerIntent.EXTRA_SPEECH_INPUT_POSSIBLY_COMPLETE_SILENCE_LENGTH_MILLIS, endSilenceMs.toLong())
        // startListening hands the intent over later, on the main looper: the pipe stays open until the session ends.
        var pipe: ParcelFileDescriptor? = null
        var feed: Feed? = null
        if ((testAudio != null || answer && onDevice && !ownMicFailed) && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            feed = Feed()
            this.feed = feed
            pipe = play(feed) { if (testAudio != null) FileSource(testAudio) else openMic() }
            testPipe = pipe
            intent.putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE, pipe)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_CHANNEL_COUNT, 1)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_SAMPLING_RATE, Capture.SAMPLE_RATE)
        }
        r.setRecognitionListener(object : RecognitionListener {
            private var partial = ""
            private var lastVoiceAt = 0L
            private var endpointAt = 0L

            /** The loudest moment the recognizer reported; none yet is as good as silence. */
            private var peakDb = Float.NEGATIVE_INFINITY

            /** Of this turn and of this engine: the on-device one may have been replaced by the default service. */
            private fun current(block: () -> Unit) { if (id == session && recognizer === r) block() }
            private fun texts(b: Bundle?) = b?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION).orEmpty()
            /** [final]: the recognizer's last word, with its [confidence] (0..1, below 0 when it has none). */
            private fun finish(text: String, final: Boolean = false, confidence: Float = -1f) {
                val now = SystemClock.uptimeMillis()
                val end = if (endpointAt > 0) endpointAt else now
                val doubt = when {
                    !final -> "partial"
                    if (feed != null) !feed.loudness.loud else peakDb < ANSWER_RMS_DB -> "faint"
                    confidence > 0f && confidence < ANSWER_CONFIDENCE -> "unsure"
                    else -> ""
                }
                Diag.log(TAG, "heard: final=$final level=${feed?.loudness?.loud ?: peakDb} confidence=$confidence ${doubt.ifEmpty { "clear" }}")
                deliver(id, text, VoiceTiming(engine, if (lastVoiceAt > 0) minOf(lastVoiceAt, end) else end, end, now, doubt))
            }

            override fun onReadyForSpeech(params: Bundle?) { Log.d(TAG, "ready") }
            override fun onBeginningOfSpeech() = current { Log.d(TAG, "speech began"); speech = true; lastVoiceAt = SystemClock.uptimeMillis() }
            override fun onRmsChanged(rmsdB: Float) = current {
                peakDb = maxOf(peakDb, rmsdB)
                if (rmsdB >= VOICE_RMS_DB && endpointAt == 0L) lastVoiceAt = SystemClock.uptimeMillis()
                // Recognizers report about -2 dB (quiet) to 10 dB (loud).
                onLevel(((rmsdB + 2f) / 12f).coerceIn(0f, 1f))
            }
            override fun onBufferReceived(buffer: ByteArray?) = Unit
            override fun onEvent(eventType: Int, params: Bundle?) = Unit

            override fun onEndOfSpeech() = current {
                Log.d(TAG, "speech ended")
                endpointAt = SystemClock.uptimeMillis()
                feed?.on = false
                onState(State.TRANSCRIBING, partial.ifBlank { "Transcribing…" })
                // Some engines never send a final. Use the last partial if they stay silent.
                main.postDelayed({ current { finish(partial) } }, finalWaitMs)
            }

            override fun onPartialResults(partialResults: Bundle?) = current {
                texts(partialResults).firstOrNull()?.takeIf { it.isNotBlank() }?.let {
                    Log.d(TAG, "partial (${it.length} chars)")
                    partial = it
                    if (endpointAt == 0L) lastVoiceAt = SystemClock.uptimeMillis()
                    onState(State.LISTENING, it)
                }
            }

            override fun onResults(results: Bundle?) = current {
                Log.d(TAG, "final")
                val text = texts(results).firstOrNull().orEmpty()
                val confidence = results?.getFloatArray(SpeechRecognizer.CONFIDENCE_SCORES)?.firstOrNull() ?: -1f
                if (text.isBlank()) finish(partial) else finish(text, final = true, confidence)
            }

            override fun onError(error: Int) = current {
                Log.i(TAG, "recognizer error $error ($engine)")
                when {
                    partial.isNotBlank() -> finish(partial)
                    // The on-device engine has no model for this language, or cannot run: use the default service.
                    onDevice && error in ON_DEVICE_FALLBACK -> {
                        recognizer?.let { runCatching { it.destroy() } }
                        recognizer = null
                        feed?.on = false
                        runCatching { pipe?.close() }
                        testPipe = null
                        system(id, false, testAudio, answer)
                    }
                    else -> fail(id, message(error))
                }
            }
        })
        try {
            r.startListening(intent)
        } catch (e: RuntimeException) {
            fail(id, "Voice input could not start.")
        }
    }

    /** A pipe that carries [source] into the recognizer at the speed of speech, until [feed] is off. */
    private fun play(feed: Feed, source: () -> PcmSource): ParcelFileDescriptor {
        val (read, write) = ParcelFileDescriptor.createPipe()
        thread(name = "parachute-feed") {
            runCatching {
                ParcelFileDescriptor.AutoCloseOutputStream(write).use { out ->
                    val opened = runCatching(source).getOrElse { ownMicFailed = true; throw it }
                    opened.use { src ->
                        val frame = ShortArray(Capture.FRAME_SAMPLES)
                        val bytes = ByteArray(frame.size * 2)
                        val end = SystemClock.uptimeMillis() + 30_000
                        while (feed.on && SystemClock.uptimeMillis() < end) {
                            val n = src.read(frame)
                            if (n <= 0) break
                            feed.loudness.add(Loudness.rms(frame, n))
                            java.nio.ByteBuffer.wrap(bytes).order(java.nio.ByteOrder.LITTLE_ENDIAN).asShortBuffer().put(frame, 0, n)
                            out.write(bytes, 0, n * 2)
                        }
                    }
                }
            }
        }
        return read
    }

    private fun message(error: Int): String = when (error) {
        SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "Didn't catch that. Try again."
        SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT, SpeechRecognizer.ERROR_SERVER -> "No connection for voice input."
        SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "Allow the microphone to talk to Parachute."
        SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "Voice input is busy. Try again in a moment."
        SpeechRecognizer.ERROR_AUDIO -> "Couldn't use the microphone."
        12, 13 -> "This language isn't available for voice input."
        else -> "Voice input failed ($error)."
    }

    internal companion object {
        /** The microphone whose words may allow something. The tests put another one here. */
        var openMic: () -> PcmSource = { MicSource() }

        private const val TAG = "ParachuteVoice"
        private const val FINAL_WAIT_MS = 1_500L
        private const val ANSWER_FINAL_WAIT_MS = 4_000L
        private const val VOICE_RMS_DB = 2f

        /** Quieter than this at its loudest, a "yes" was not said to this phone (about -2 is silence, 10 is loud). */
        private const val ANSWER_RMS_DB = 2f

        /** Below this the recognizer itself was guessing. */
        private const val ANSWER_CONFIDENCE = 0.5f

        /** ERROR_CLIENT, ERROR_SERVER, ERROR_LANGUAGE_NOT_SUPPORTED, ERROR_LANGUAGE_UNAVAILABLE, ERROR_SERVER_DISCONNECTED, ERROR_CANNOT_CHECK_SUPPORT. */
        private val ON_DEVICE_FALLBACK = setOf(4, 5, 11, 12, 13, 14)
    }
}
