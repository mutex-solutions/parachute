package dev.parachute.android

import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.json.JSONObject

/** What a finished task may still change, and what is kept of it. */
class ResultTest : AppTest() {
    @Test fun aLateReportOfOneTaskLeavesTheNextOneOnThePill() {
        settings { it.copy(voiceOut = "phone") }
        val s = session(); working(s, "first")
        finishTask()
        working(s, "second")
        idle(9_000) // No audio started: the first task reports after eight seconds.
        assertTrue("${UiBus.current}", UiBus.current is UiState.Working)
    }

    @Test fun anOldResultsTimerLeavesANewProblemOnThePill() {
        settings { it.copy(keepListening = false) }
        val s = session(); working(s, "first")
        finishTask(); idle(3_000)
        offline(); type(s, "second")
        assertTrue(UiBus.current is UiState.Error)
        idle(10_000)
        assertTrue("${UiBus.current}", UiBus.current is UiState.Error)
    }

    @Test fun anOldResultDoesNotListenUnderANewProblem() {
        val s = session(); working(s, "first")
        finishTask()
        offline(); type(s, "second"); idle(2_000)
        assertFalse(mic(s))
        assertTrue("${UiBus.current}", UiBus.current is UiState.Error)
    }

    @Test fun aModelOnThisPhoneNeedsNoNetwork() {
        settings { it.copy(api = "openai", baseUrl = "http://127.0.0.1:8080/v1") }
        offline()
        val s = session(); working(s, "first")
    }

    @Test fun aModelElsewhereNeedsANetwork() {
        offline()
        val s = session(); type(s, "first")
        assertEquals(emptyList<String>(), started)
        assertTrue((UiBus.current as UiState.Error).message.startsWith("No internet connection"))
    }

    @Test fun noAnswerIsNotRecordedAsANo() {
        script = { host ->
            // Nobody answers: this takes the approval's own twenty seconds.
            host.call("approve", """{"what":"click \"Delete\""}""")
            JSONObject().put("ok", true).put("user_text", "Not done.")
                .put("outcome", JSONObject().put("ok", false).put("end", "refused").put("summary", "the user did not approve: click \"Delete\""))
        }
        val s = session(); type(s, "delete it")
        Thread.sleep(20_000)
        until("recorded") { java.io.File(app.filesDir, "runs.jsonl").exists() }
        val run = JSONObject(java.io.File(app.filesDir, "runs.jsonl").readLines().last())
        val shown = dev.parachute.android.app.Kit.humanResult(false, false, run.optString("summary"), "delete it", run.optString("text"))
        assertFalse(shown, "said no" in shown)
        assertTrue(shown, "o answer" in shown)
    }

    @Test fun aSpokenNoIsRecordedAsANo() {
        val shown = dev.parachute.android.app.Kit.humanResult(false, false, "the user did not approve: click \"Delete\"", "delete it", "Not done.")
        assertTrue(shown, "you said no" in shown)
    }
}
