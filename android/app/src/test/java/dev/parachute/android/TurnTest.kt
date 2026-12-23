package dev.parachute.android

import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import dev.parachute.android.voice.VoiceInput
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Whose words are a request, when a turn ends, and when the microphone closes. */
class TurnTest : AppTest() {
    @Test fun aLateTranscriptOfItsOwnReplyIsNoRequest() {
        settings { it.copy(voiceOut = "phone") }
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        Speaker.say(app, "The battery is at eighty percent", SettingsStore(app).load()); idle(1_000)
        Speaker.stop()
        val end = Speaker.lastSaidEndedAt
        idle(1_700) // The end of speech, the upload and the answer.
        heard(s, "The battery is at eighty percent", spokenAt = end - 100); Thread.sleep(100); idle()
        assertEquals(emptyList<String>(), started)
    }

    @Test fun theSameWordsSaidLaterAreARequest() {
        settings { it.copy(voiceOut = "phone") }
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        Speaker.say(app, "Open the clock", SettingsStore(app).load()); idle(1_000)
        Speaker.stop(); idle(3_000)
        heard(s, "Open the clock")
        until("the request runs") { started.isNotEmpty() }
    }

    /** Our own recorder has no words before the end: it reports "…" when speech begins. */
    @Test fun anUnfinishedSentenceWaitsWhileTheUserGoesOnTalking() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        heard(s, "open the clock and"); idle(100)
        voiceState(s, VoiceInput.State.LISTENING, "…")
        idle(5_000); Thread.sleep(100); idle()
        assertEquals(emptyList<String>(), started)
        heard(s, "set a timer")
        until("the whole sentence runs") { started.isNotEmpty() }
        assertEquals(listOf("open the clock and set a timer"), started)
    }

    @Test fun anUnfinishedSentenceRunsWhenTheRestWasOnlyNoise() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        heard(s, "open the clock and"); idle(100)
        voiceState(s, VoiceInput.State.LISTENING, "…")
        voiceState(s, VoiceInput.State.ERROR, "Didn't hear anything. Try again.")
        idle(3_000)
        until("what there is runs") { started.isNotEmpty() }
        assertEquals(listOf("open the clock and"), started)
    }

    @Test fun anUnfinishedSentenceIsForgottenWhenAnotherRequestIsTyped() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        heard(s, "open the clock and")
        working(s, "open notes")
        finishTask(); idle(5_000); Thread.sleep(100); idle()
        assertEquals(listOf("open notes"), started)
    }

    @Test fun theWordsOfAnUnfinishedSentenceStayOnThePill() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        heard(s, "open the clock and"); idle(100)
        assertTrue("${UiBus.current}", (UiBus.current as UiState.Listening).partial.startsWith("open the clock and"))
    }

    @Test fun theMicrophoneClosesAfterSilenceEvenIfTheRecognizerNeverEnds() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        val r = recognizer()
        for (i in 0 until 60) { r.triggerOnRmsChanged(-2f); idle(1_000) }
        assertFalse(mic(s))
        assertEquals(UiState.Idle, UiBus.current)
    }

    @Test fun speakingKeepsTheMicrophoneOpen() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        val r = recognizer()
        for (i in 0 until 60) { r.triggerOnPartialResults(words("word $i")); idle(1_000) }
        assertTrue(mic(s))
    }

    @Test fun theFirstTypedTaskHonoursNoInterrupting() {
        settings { it.copy(voiceOut = "phone", bargeIn = false) }
        val s = session(); working(s, "first")
        finishTask()
        setField(Speaker, "speaking", "Done.")
        idle(2_000)
        assertFalse("listens while it speaks", mic(s))
    }
}
