package dev.parachute.android

import android.Manifest
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.assist.PlanCheck
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.Shadows.shadowOf
import java.util.concurrent.CopyOnWriteArrayList

/** "Show me the plan first": how a plan is answered, and what the microphone does then. */
class PlanTest : AppTest() {
    private val answers = CopyOnWriteArrayList<JSONObject>()

    /** With "stay open" on it opens again during the task, for a "stop" only (VoiceAnswerTest). */
    @Test fun aTappedStartClosesTheMicrophone() {
        settings { it.copy(keepListening = false) }
        planFirst(answers)
        val s = session(); type(s, "dark mode")
        until("the plan listens") { UiBus.current is UiState.Plan && mic(s) }
        val hearing = recognizer()
        UiBus.act(UiAction.PlanAnswer(true))
        until("answered") { answers.isNotEmpty() }; idle(500)
        assertFalse("the microphone is open while the task acts", mic(s))
        hearing.triggerOnRmsChanged(8f); idle(100)
        assertTrue("${UiBus.current}", UiBus.current is UiState.Working)
    }

    @Test fun aPlanRefusedFromTheShadeClosesTheMicrophone() {
        settings { it.copy(keepListening = false) }
        planFirst(answers)
        val s = session(); type(s, "dark mode")
        until("the plan listens") { UiBus.current is UiState.Plan && mic(s) }
        PlanCheck.answer(false) // The task notification's Stop, the tile and Home answer like this.
        until("answered") { answers.isNotEmpty() }; idle(200)
        assertFalse(mic(s))
    }

    @Test fun aTypedPlanStaysWithoutTheMicrophonePermission() {
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
        planFirst(answers)
        val s = session(); type(s, "dark mode")
        until("the plan") { PlanCheck.pending }; idle(1_000)
        assertTrue("${UiBus.current}", UiBus.current is UiState.Plan)
        UiBus.act(UiAction.PlanAnswer(true))
        until("answered") { answers.isNotEmpty() }
        assertEquals("approve", answers[0].optString("answer"))
    }

    @Test fun goAheadAnswersShallIGoAhead() {
        settings { it.copy(voiceOut = "phone") }
        planFirst(answers)
        val s = session(); type(s, "dark mode")
        until("the plan listens") { UiBus.current is UiState.Plan && mic(s) && Speaker.speaking?.contains("Settings") == true }
        recognizer().triggerOnRmsChanged(8f); recognizer().triggerOnResults(words("go ahead"))
        until("answered") { answers.isNotEmpty() }
        assertEquals("go ahead", answers[0].optString("said"))
    }

    @Test fun thePlansOwnWordsAreStillAnEcho() {
        settings { it.copy(voiceOut = "phone") }
        planFirst(answers)
        val s = session(); type(s, "dark mode")
        until("the plan listens") { UiBus.current is UiState.Plan && mic(s) && Speaker.speaking?.contains("Settings") == true }
        recognizer().triggerOnRmsChanged(8f); recognizer().triggerOnResults(words("I'll open settings")); idle(100); Thread.sleep(100)
        assertTrue(PlanCheck.pending)
    }

    @Test fun anotherRequestLeavesAWaitingPlanAlone() {
        planFirst(answers)
        val s = session(); type(s, "dark mode")
        until("the plan listens") { UiBus.current is UiState.Plan && mic(s) }
        type(s, "show storage"); idle(300)
        assertTrue("${UiBus.current}", UiBus.current is UiState.Plan)
        assertTrue("the plan can no longer be answered by voice", mic(s))
        assertEquals(listOf("dark mode"), started)
    }
}
