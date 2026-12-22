package dev.parachute.android

import android.content.Intent
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.assist.ParachuteTile
import dev.parachute.android.assist.TalkActivity
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf

/** The open session: opening, closing, a second request, and what stays behind. */
class SessionTest : AppTest() {
    @Test fun aSecondRequestLeavesTheRunningOneOnThePill() {
        val s = session(); working(s, "first")
        type(s, "second")
        assertTrue("${UiBus.current}", UiBus.current is UiState.Working)
        assertEquals(listOf("first"), started)
    }

    @Test fun closingDuringATaskLeavesNoRunningNotification() {
        val s = session(); send(s, AssistantService.ACTION_OPEN); working(s, "first")
        Robolectric.buildService(AgentService::class.java).create().get().onStartCommand(Intent(), 0, 1); idle()
        send(s, AssistantService.ACTION_CLOSE); s.onDestroy()
        finishTask(); idle(20_000)
        assertNull(shade()[1])
    }

    @Test fun stopFromAnOldNotificationOpensNothing() {
        val s = session(); send(s, AssistantService.ACTION_STOP)
        assertTrue(shadowOf(s).isStoppedBySelf)
        assertFalse(AssistantService.isOpen)
    }

    @Test fun anotherAppCannotCloseTheAssistant() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        while (shadowOf(app).nextStartedService != null) Unit
        Robolectric.buildActivity(TalkActivity::class.java, Intent("dev.parachute.android.TALK").putExtra("source", "tile")).create()
        val sent = generateSequence { shadowOf(app).nextStartedService }.map { it.action }.toList()
        assertFalse("$sent", AssistantService.ACTION_CLOSE in sent)
        assertTrue(AssistantService.isOpen)
    }

    @Test fun theTileClosesAnOpenSessionWhateverIsMissing() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        accessibility(null)
        while (shadowOf(app).nextStartedService != null) Unit
        Robolectric.buildService(ParachuteTile::class.java).create().get().onClick(); idle()
        assertFalse(AssistantService.isOpen)
    }

    @Test fun losingAccessibilityClosesTheSessionAndStopsTheTask() {
        val s = session(); working(s, "first")
        access.onUnbind(null); idle()
        assertFalse(AssistantService.isOpen)
        assertEquals("the core was not told to stop", 1, Core.cancelled.size)
        finishTask(); idle(2_000)
        assertFalse(mic(s))
    }

    @Test fun aRequestThatCannotStartLeavesNoSessionWithoutAPill() {
        accessibility(null)
        val s = session(); type(s, "open files"); idle(100)
        assertFalse(AssistantService.isOpen)
        assertTrue(shadowOf(s).isStoppedBySelf)
        assertTrue(org.robolectric.shadows.ShadowToast.getTextOfLatestToast().startsWith("Accessibility is off"))
    }

    @Test fun openingAgainKeepsWhatTheNotificationSays() {
        val s = session(); working(s, "first"); idle(100)
        val before = shade()[3]
        assertNotEquals("Parachute is open", before)
        send(s, AssistantService.ACTION_OPEN); idle(100)
        assertEquals(before, shade()[3])
    }

    @Test fun openingAgainWhileListeningEndsTheTurn() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        val first = org.robolectric.shadows.ShadowSpeechRecognizer.getLatestSpeechRecognizer()
        recognizer().triggerOnPartialResults(words("show clock")); idle()
        send(s, AssistantService.ACTION_OPEN)
        assertTrue("the words were thrown away", first === org.robolectric.shadows.ShadowSpeechRecognizer.getLatestSpeechRecognizer())
        recognizer().triggerOnResults(words("show clock"))
        until("the request runs") { "show clock" in started }
    }

    @Test fun onAndroid11To13TheServiceHoldsTheMicrophone() {
        val sdk = android.os.Build.VERSION.SDK_INT
        org.robolectric.util.ReflectionHelpers.setStaticField(android.os.Build.VERSION::class.java, "SDK_INT", 33)
        try {
            val s = session(); send(s, AssistantService.ACTION_OPEN)
            assertEquals(android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE, s.foregroundServiceType)
        } finally {
            org.robolectric.util.ReflectionHelpers.setStaticField(android.os.Build.VERSION::class.java, "SDK_INT", sdk)
        }
    }

    @Test fun closingDuringATaskSaysNothingAfterwards() {
        settings { it.copy(voiceOut = "phone") }
        val s = session(); working(s, "first")
        UiBus.act(UiAction.Dismiss); idle()
        finishTask()
        assertNotEquals("Stopped.", Speaker.lastSaid)
    }
}
