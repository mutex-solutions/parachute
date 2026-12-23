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
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit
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

    /**
     * Ends our own recording and forgets it, so that another can [start]; [words] still gets its text, if there is
     * any. False, and nothing changes, when Android's recognizer listens: it gives its words as they come.
     */
    fun letGo(words: (String) -> Unit): Boolean {
        if (!listening || capture == null) return false
        late = session to words
        cancel()
        return true
    }
    /** Not [main]: [cancel] empties that one. */
    private val lateTexts = Handler(Looper.getMainLooper())
    @Volatile private var late: Pair<Int, (String) -> Unit>? = null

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
        if (id != session) {
            late?.takeIf { it.first == id }?.let { late = null; if (text.isNotBlank()) it.second(text) }
            return
        }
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
        // Ours before its thread starts, so that [cancel] always finds it. It opens the microphone on that thread.
        val c = Capture({ if (testAudio != null) FileSource(testAudio) else MicSource() }, endSilenceMs)
        capture = c
        thread(name = "parachute-listen") {
            try {
                var frames = 0
                val heard = c.record(
                    onSpeech = { main.post { if (id == session) onState(State.LISTENING, "…") } },
                    // Every third 20 ms frame is enough for a level meter.
                    onLevel = { level -> if (frames++ % 3 == 0) main.post { if (id == session) onLevel(level) } },
                )
                if (id != session && late?.first != id) return@thread
                if (heard == null) {
                    main.post { fail(id, "Didn't hear anything. Try again.") }
                    return@thread
                }
                main.post { if (id == session) onState(State.TRANSCRIBING, "Transcribing…") }
                val text = transcribe(heard.wav)
                val timing = VoiceTiming(engine, heard.lastVoiceAt, heard.endpointAt, SystemClock.uptimeMillis(), if (heard.loud) "" else "faint")
                (if (id == session) main else lateTexts).post { deliver(id, text, timing) }
            } catch (e: Exception) {
                Log.w(TAG, "scribe failed: ${e.javaClass.simpleName}")
                main.post { fail(id, e.message?.take(120) ?: "Voice input failed.") }
            }
        }
    }

    // ---- Android SpeechRecognizer ------------------------------------------------------------------------------

    /**
     * [answer]: a yes may allow something, so this measures its loudness itself: no recognizer's own numbers tell (see
     * [Loudness]). Our microphone runs beside the recognizer's, which Android allows an assistant. Feeding it ours
     * instead does not work: Google's service then sends a final without text. When ours hears nothing, the yes is
     * "faint" and the step needs a tap.
     */
    private fun system(id: Int, onDevice: Boolean, testAudio: File?, answer: Boolean, again: Boolean = false) {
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
        if (answer && testAudio == null) {
            feed = Feed()
            this.feed = feed
            play(feed, null) { openMic() }
        }
        if (testAudio != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            feed = Feed()
            this.feed = feed
            val (read, write) = ParcelFileDescriptor.createPipe()
            pipe = read
            play(feed, write) { FileSource(testAudio) }
            testPipe = pipe
            intent.putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE, pipe)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_CHANNEL_COUNT, 1)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
                .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_SAMPLING_RATE, Capture.SAMPLE_RATE)
        }
        // Now and then a recognizer that starts right after another one ended never answers: no "ready", no error, and
        // a "stop" said into it is lost. Then a new one is started, once. A test file cannot be read twice.
        val deaf = Runnable {
            if (id != session || recognizer !== r || speech) return@Runnable
            Log.w(TAG, "the recognizer does not answer ($engine)")
            if (again) { fail(id, "Voice input did not start. Try again in a moment."); return@Runnable }
            recognizer = null
            runCatching { r.cancel(); r.destroy() }
            feed?.on = false
            system(id, onDevice, null, answer, again = true)
        }
        r.setRecognitionListener(object : RecognitionListener {
            private var partial = ""
            private var lastVoiceAt = 0L
            private var endpointAt = 0L
            private var startedAt = SystemClock.uptimeMillis()

            /** Of this turn and of this engine: the on-device one may have been replaced by the default service. */
            private fun current(block: () -> Unit) {
                if (id != session || recognizer !== r) return
                main.removeCallbacks(deaf) // It answers.
                block()
            }
            private fun texts(b: Bundle?) = b?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION).orEmpty()
            /** [final]: the recognizer's last word, with its [confidence] (0..1, below 0 when it has none). */
            private fun finish(text: String, final: Boolean = false, confidence: Float = -1f) {
                val now = SystemClock.uptimeMillis()
                val end = if (endpointAt > 0) endpointAt else now
                val doubt = when {
                    !final -> "partial"
                    feed?.loudness?.loud(startedAt - ONSET_MS, end, endSilenceMs + 500L) != true -> "faint"
                    confidence >= 0f && confidence < ANSWER_CONFIDENCE -> "unsure"
                    else -> ""
                }
                Diag.log(TAG, "heard: final=$final loudest=${feed?.loudness?.peak} ended=${feed?.loudness?.lag} confidence=$confidence ${doubt.ifEmpty { "clear" }}")
                deliver(id, text, VoiceTiming(engine, if (lastVoiceAt > 0) minOf(lastVoiceAt, end) else end, end, now, doubt))
            }

            override fun onReadyForSpeech(params: Bundle?) = current { Log.d(TAG, "ready") }
            override fun onBeginningOfSpeech() = current { Log.d(TAG, "speech began"); speech = true; startedAt = SystemClock.uptimeMillis(); lastVoiceAt = startedAt }
            override fun onRmsChanged(rmsdB: Float) = current {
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
            if (testAudio == null) main.postDelayed(deaf, if (again) READY_AGAIN_MS else READY_MS)
        } catch (e: RuntimeException) {
            fail(id, "Voice input could not start.")
        }
    }

    /**
     * Measures [source] until [feed] is off, and carries it into the recognizer through [pipe]. A second thread
     * writes: a recognizer that does not read the pipe must not hold up the measuring.
     */
    private fun play(feed: Feed, pipe: ParcelFileDescriptor?, source: () -> PcmSource) {
        val frames = ArrayBlockingQueue<ByteArray>(FEED_FRAMES)
        thread(name = "parachute-mic") {
            runCatching {
                source().use { src ->
                    val frame = ShortArray(Capture.FRAME_SAMPLES)
                    val end = SystemClock.uptimeMillis() + 30_000
                    while (feed.on && SystemClock.uptimeMillis() < end) {
                        val n = src.read(frame)
                        if (n <= 0) break
                        feed.loudness.add(Loudness.rms(frame, n))
                        if (pipe == null) continue
                        val bytes = ByteArray(n * 2)
                        java.nio.ByteBuffer.wrap(bytes).order(java.nio.ByteOrder.LITTLE_ENDIAN).asShortBuffer().put(frame, 0, n)
                        frames.offer(bytes)
                    }
                }
            }.onFailure { Log.w(TAG, "no microphone to measure: ${it.javaClass.simpleName}") }
            feed.on = false
        }
        if (pipe != null) thread(name = "parachute-feed") {
            runCatching {
                ParcelFileDescriptor.AutoCloseOutputStream(pipe).use { out ->
                    while (feed.on || frames.isNotEmpty()) frames.poll(100, TimeUnit.MILLISECONDS)?.let(out::write)
                }
            }
        }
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

        /** How long a recognizer may take to say that it listens (normally under a second), and the second one. */
        private const val READY_MS = 2_000L
        private const val READY_AGAIN_MS = 5_000L
        /** Ten seconds of 20 ms frames. */
        private const val FEED_FRAMES = 500
        private const val ANSWER_FINAL_WAIT_MS = 4_000L
        private const val VOICE_RMS_DB = 2f

        /** How long after the first sound the recognizer says that speech began. */
        private const val ONSET_MS = 700L

        /** Below this the recognizer itself was guessing. */
        private const val ANSWER_CONFIDENCE = 0.5f

        /** ERROR_CLIENT, ERROR_SERVER, ERROR_LANGUAGE_NOT_SUPPORTED, ERROR_LANGUAGE_UNAVAILABLE, ERROR_SERVER_DISCONNECTED, ERROR_CANNOT_CHECK_SUPPORT. */
        private val ON_DEVICE_FALLBACK = setOf(4, 5, 11, 12, 13, 14)
    }
}
