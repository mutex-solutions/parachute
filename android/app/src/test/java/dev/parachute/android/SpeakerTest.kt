package dev.parachute.android

import android.media.AudioTrack
import android.speech.tts.TextToSpeech
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import org.robolectric.shadows.ShadowAudioTrack
import org.robolectric.shadows.ShadowTextToSpeech
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.net.URLStreamHandler
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** An engine that refuses every line. */
@Implements(TextToSpeech::class)
class RefusingSpeech : ShadowTextToSpeech() {
    @Implementation override fun speak(text: CharSequence?, mode: Int, params: android.os.Bundle?, id: String?): Int = TextToSpeech.ERROR
}

/** When the audio track is let go. */
@Implements(AudioTrack::class)
class TimedTrack : ShadowAudioTrack() {
    @Implementation protected fun native_release() { released = android.os.SystemClock.uptimeMillis(); done.countDown() }
    companion object { @Volatile var released = 0L; @Volatile var done = CountDownLatch(1) }
}

class SpeakerTest : AppTest() {
    private fun reset(tts: TextToSpeech?, ready: Boolean) {
        setField(Speaker, "tts", tts); setField(Speaker, "ready", ready)
    }

    private fun onInit(status: Int) =
        Speaker::class.java.getDeclaredMethod("onInit", Int::class.java).apply { isAccessible = true }.invoke(Speaker, status)

    /** Without any engine Android reports the failure from inside the constructor, before there is an instance. */
    @Test fun aPhoneWithoutASpeechEngineIsNotSpeakingForever() {
        reset(null, false)
        Speaker.say(app, "Done.", AppSettings())
        reset(null, false)
        onInit(TextToSpeech.ERROR)
        reset(TextToSpeech(app, null), false) // The constructor returns: what is assigned then is the dead engine.
        idle(60_000)
        assertNull(Speaker.speaking)
    }

    @Test @Config(sdk = [34], shadows = [RefusingSpeech::class]) fun aRefusedLineIsNotBeingSpoken() {
        reset(TextToSpeech(app, null), false); onInit(TextToSpeech.SUCCESS)
        Speaker.say(app, "Done.", AppSettings()); idle(1_000)
        assertNull(Speaker.speaking)
        assertEquals(0, field<Map<*, *>>(Speaker, "started").size)
    }

    @Test @Config(sdk = [34], shadows = [SilentSpeech::class]) fun stoppedLinesAreForgotten() {
        reset(TextToSpeech(app, null), false); onInit(TextToSpeech.SUCCESS)
        repeat(4) { Speaker.say(app, "line $it", AppSettings()); Speaker.stop(); idle() }
        assertEquals(0, field<Map<*, *>>(Speaker, "started").size)
    }

    @Test @Config(sdk = [34], shadows = [TimedTrack::class]) fun theEndOfAReplyIsPlayed() {
        val pcm = ByteArray(12_800) // 0.4 s of 16 kHz 16-bit mono: a short "Done."
        runCatching {
            URL.setURLStreamHandlerFactory { p ->
                if (p != "https") null else object : URLStreamHandler() {
                    override fun openConnection(u: URL) = object : HttpURLConnection(u) {
                        override fun connect() = Unit
                        override fun disconnect() = Unit
                        override fun usingProxy() = false
                        override fun getOutputStream() = ByteArrayOutputStream()
                        override fun getResponseCode() = 200
                        override fun getInputStream() = ByteArrayInputStream(pcm)
                    }
                }
            }
        }
        TimedTrack.done = CountDownLatch(1)
        var first = 0L
        Speaker.say(app, "Done.", AppSettings(key = "k", model = "m", elevenKey = "e", voiceOut = "elevenlabs")) { first = android.os.SystemClock.uptimeMillis() }
        // The phone's clock stands still in these tests: move it while the stream plays.
        val until = System.nanoTime() + 20_000_000_000
        while (!TimedTrack.done.await(10, TimeUnit.MILLISECONDS) && System.nanoTime() < until) {
            if (first > 0) org.robolectric.shadows.ShadowSystemClock.advanceBy(java.time.Duration.ofMillis(10))
        }
        assertEquals("the track was not let go", 0, TimedTrack.done.count)
        val ms = TimedTrack.released - first
        assertTrue("let go after $ms ms, with 400 ms to play", ms >= 390)
    }
}

/** An engine that takes every line and never starts one. */
@Implements(TextToSpeech::class)
class SilentSpeech : ShadowTextToSpeech() {
    @Implementation override fun speak(text: CharSequence?, mode: Int, params: android.os.Bundle?, id: String?): Int = TextToSpeech.SUCCESS
}
