// SPDX-License-Identifier: Apache-2.0
// Origin: adapted from jarvis-assistant (https://github.com/Bwarhness/jarvis-assistant), commit b7570cc,
// app/src/main/java/dk/foss/jarvis/voice/AudioCapture.kt (Apache-2.0): the capture loop with noise-floor
// calibration, pre-roll, end-of-speech silence, minimum-speech rule and the WAV header.
// Changed by Parachute: 20 ms frames, a shorter end silence, the audio can come from a file (for tests),
// the result is WAV bytes in memory with the time speech ended, no Android main-thread posting.
package dev.parachute.android.voice

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.SystemClock
import java.io.ByteArrayOutputStream
import java.io.Closeable
import java.io.File
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.sqrt

/** 16 kHz mono 16-bit PCM, one frame at a time. */
interface PcmSource : Closeable {
    /** Fills [frame] and returns the samples read, 0 or less when the source has ended. Blocks in real time. */
    fun read(frame: ShortArray): Int
}

/** The microphone. The caller has checked RECORD_AUDIO. */
@SuppressLint("MissingPermission")
class MicSource : PcmSource {
    private val record = AudioRecord(
        MediaRecorder.AudioSource.VOICE_RECOGNITION, Capture.SAMPLE_RATE, AudioFormat.CHANNEL_IN_MONO,
        AudioFormat.ENCODING_PCM_16BIT,
        maxOf(AudioRecord.getMinBufferSize(Capture.SAMPLE_RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT), Capture.SAMPLE_RATE),
    )

    init {
        check(record.state == AudioRecord.STATE_INITIALIZED) { "the microphone is not available" }
        record.startRecording()
    }

    override fun read(frame: ShortArray): Int = record.read(frame, 0, frame.size)

    override fun close() {
        runCatching { record.stop() }
        record.release()
    }
}

/**
 * A 16 kHz mono 16-bit WAV file played at the speed of speech, as if it came from the microphone. For tests on
 * devices without one (the emulator); silence follows the file so the end of speech is found the normal way.
 */
class FileSource(file: File) : PcmSource {
    private val input: InputStream = file.inputStream().buffered().also { it.skip(WAV_HEADER.toLong()) }
    private val startAt = SystemClock.uptimeMillis()
    private var played = 0L

    override fun read(frame: ShortArray): Int {
        val bytes = ByteArray(frame.size * 2)
        var n = 0
        while (n < bytes.size) {
            val r = input.read(bytes, n, bytes.size - n)
            if (r <= 0) break
            n += r
        }
        // After the file: silence, so a file without trailing silence still ends.
        ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).asShortBuffer().get(frame)
        played += frame.size * 1000L / Capture.SAMPLE_RATE
        val ahead = startAt + played - SystemClock.uptimeMillis()
        if (ahead > 0) Thread.sleep(ahead)
        return frame.size
    }

    override fun close() = input.close()

    private companion object {
        const val WAV_HEADER = 44
    }
}

/**
 * Tells words said to this phone from words in the next room, by the raw level of 20 ms frames: -38 dBFS for 120 ms,
 * as on the desktop (parachute-voice, pcm.rs). A recognizer's own numbers cannot: Google's evens the volume out
 * and reports its loudest level, and a high confidence, also for a "yes" 50 dB down.
 */
class Loudness {
    private val lock = Any()
    private val frames = ArrayDeque<Pair<Long, Double>>()

    /** The loudest frame so far, in dBFS, for the log. */
    @Volatile var peak = -120
        private set

    /** How long before the end the last sound was, for the log. */
    @Volatile var lag = -1L
        private set

    fun add(rms: Double, at: Long = SystemClock.uptimeMillis()) = synchronized(lock) {
        if (rms > 0) peak = maxOf(peak, (20 * kotlin.math.log10(rms / 32768)).toInt())
        frames.addLast(at to rms)
        if (frames.size > KEPT) frames.removeFirst()
    }

    /**
     * Whether the last words between the times [from] and [to] were loud: a knock or a voice on TV before them, or a
     * few clicks far apart, do not lend a faint "yes" their level.
     */
    fun loud(from: Long, to: Long, noticedMs: Long = END_NOTICED_MS): Boolean = synchronized(lock) {
        val heard = frames.filter { it.first in maxOf(from, to - LAST_WORDS_MS)..to }
        // The words are the last thing before the end. A knock long before it says nothing about them.
        val sound = lastSound(heard.map { it.second })
        if (sound.last >= 0) lag = to - heard[sound.last].first
        if (sound.last < 0 || heard[sound.last].first < to - maxOf(noticedMs, END_NOTICED_MS)) return false
        heard.slice(sound).map { it.second }.map { it >= ANSWER_RMS }.windowed(ANSWER_WINDOW, partialWindows = true).any { w -> w.count { it } >= ANSWER_FRAMES }
    }

    /** The last stretch of [heard] that stands out from the room; all of it when nothing does. */
    private fun lastSound(heard: List<Double>): IntRange {
        val room = maxOf(heard.sorted().getOrElse(heard.size / 5) { 0.0 }, QUIETEST_ROOM)
        var end = -1
        var begin = -1
        var sounds = 0
        for (i in heard.indices.reversed()) {
            if (heard[i] >= room * STANDS_OUT) {
                if (end < 0) end = i
                begin = i
                sounds++
            } else if (end >= 0 && begin - i > PAUSE) {
                if (sounds >= ANSWER_FRAMES) break
                // A click behind the words.
                end = -1
                sounds = 0
            }
        }
        return if (end >= 0 && sounds >= ANSWER_FRAMES) begin..end else heard.indices
    }

    companion object {
        private const val ANSWER_RMS = 412.0
        private const val ANSWER_FRAMES = 6

        /** The six stand within 200 ms. */
        private const val ANSWER_WINDOW = 10

        /** An answer is short, and the end is noticed up to a second after it. */
        private const val LAST_WORDS_MS = 2_500L
        /** Google's recognizer reports the end of speech 740 to 1170 ms after the last sound (measured). */
        private const val END_NOTICED_MS = 1_300L
        private const val KEPT = 500

        /** 6 dB over the quietest fifth. */
        private const val STANDS_OUT = 2.0
        private const val QUIETEST_ROOM = 10.0

        /** 300 ms without sound end a stretch. */
        private const val PAUSE = 15

        fun rms(buf: ShortArray, n: Int): Double {
            var sum = 0.0
            for (i in 0 until n) { val v = buf[i].toDouble(); sum += v * v }
            return if (n > 0) sqrt(sum / n) else 0.0
        }
    }
}

/** One utterance: [loud] when it was said to this phone and not somewhere in the next room; WAV bytes, and when its speech ended and when the end was decided (uptime milliseconds). */
class Utterance(val wav: ByteArray, val lastVoiceAt: Long, val endpointAt: Long, val loud: Boolean = false)

/** Records one utterance from the source that [open] opens, and finds its end by loudness. Blocking; run it on a worker thread. */
class Capture(private val open: () -> PcmSource, private val endSilenceMs: Int = END_SILENCE_MS) {
    @Volatile private var active = true

    /** Ends the recording now; what was heard so far is the utterance. Before [record], nothing is ever opened. */
    fun finish() { active = false }

    /** Null when nobody spoke. [onLevel] gets 0..1 per frame for a level meter; [onSpeech] fires once. */
    fun record(onSpeech: () -> Unit = {}, onLevel: (Float) -> Unit = {}): Utterance? = if (!active) null else open().use { src ->
        val frame = ShortArray(FRAME_SAMPLES)
        val pcm = ByteArrayOutputStream()
        // The frames just before speech was detected: without them the first word loses its start.
        val preRoll = ArrayDeque<ByteArray>()
        var threshold = SPEECH_RMS
        var calibration = 0.0
        var calibrated = 0
        var speechStarted = false
        var loudFrames = 0
        var silenceMs = 0
        var elapsedMs = 0
        var lastVoiceAt = 0L
        val loudness = Loudness()
        while (active) {
            val n = src.read(frame)
            if (n <= 0) break
            elapsedMs += FRAME_MS
            val level = Loudness.rms(frame, n)
            loudness.add(level)
            onLevel((level / 8000.0).coerceIn(0.0, 1.0).toFloat())
            if (elapsedMs <= CALIBRATION_MS) {
                // The room's noise sets the bar: speech must be clearly louder than it.
                calibration += level
                calibrated++
                threshold = (calibration / calibrated * NOISE_MULTIPLIER).coerceIn(NOISE_FLOOR_MIN, SPEECH_RMS)
            }
            val bytes = ByteArray(n * 2)
            ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).asShortBuffer().put(frame, 0, n)
            if (level > threshold) {
                loudFrames++
                if (loudFrames >= START_FRAMES && !speechStarted) {
                    speechStarted = true
                    while (preRoll.isNotEmpty()) pcm.write(preRoll.removeFirst())
                    onSpeech()
                }
                silenceMs = 0
                lastVoiceAt = SystemClock.uptimeMillis()
            } else if (speechStarted) {
                silenceMs += FRAME_MS
            } else {
                loudFrames = 0 // A click: neither the start of speech nor part of it.
            }
            if (speechStarted) {
                pcm.write(bytes)
            } else {
                preRoll.addLast(bytes)
                if (preRoll.size > PREROLL_MS / FRAME_MS) preRoll.removeFirst()
            }
            if ((speechStarted && silenceMs >= endSilenceMs) || elapsedMs >= MAX_MS || (!speechStarted && elapsedMs >= NO_SPEECH_MS)) break
        }
        // Too little real speech is noise; a transcriber invents words for it.
        if (!speechStarted || loudFrames < MIN_SPEECH_MS / FRAME_MS) return null
        Utterance(wav(pcm.toByteArray()), lastVoiceAt, SystemClock.uptimeMillis(), loud = loudness.loud(0, lastVoiceAt))
    }

    companion object {
        const val SAMPLE_RATE = 16000
        const val FRAME_MS = 20
        const val FRAME_SAMPLES = SAMPLE_RATE * FRAME_MS / 1000
        private const val PREROLL_MS = 400
        private const val SPEECH_RMS = 1000.0
        private const val NOISE_MULTIPLIER = 2.5
        private const val NOISE_FLOOR_MIN = 300.0
        private const val CALIBRATION_MS = 300
        private const val START_FRAMES = 3

        /** Silence that ends the utterance. Under about 500 ms cuts people off after a short pause. */
        const val END_SILENCE_MS = 700
        private const val NO_SPEECH_MS = 8000
        private const val MAX_MS = 30000
        private const val MIN_SPEECH_MS = 300

        /** [pcm] with a 44-byte WAV header in front. */
        fun wav(pcm: ByteArray): ByteArray {
            val h = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
            h.put("RIFF".toByteArray()).putInt(pcm.size + 36).put("WAVE".toByteArray())
            h.put("fmt ".toByteArray()).putInt(16).putShort(1).putShort(1)
            h.putInt(SAMPLE_RATE).putInt(SAMPLE_RATE * 2).putShort(2).putShort(16)
            h.put("data".toByteArray()).putInt(pcm.size)
            return h.array() + pcm
        }
    }
}
