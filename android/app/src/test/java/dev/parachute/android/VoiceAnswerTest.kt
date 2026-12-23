package dev.parachute.android

import dev.parachute.android.assist.AssistantService
import dev.parachute.android.assist.StepAsk
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.shadows.ShadowSpeechRecognizer
import java.util.concurrent.CopyOnWriteArrayList

/** Nothing needs a finger: risky steps, "stop", trying again and closing, all by voice, and the rules for a yes. */
class VoiceAnswerTest : AppTest() {
    private val allowed = CopyOnWriteArrayList<Boolean>()

    /** A task that waits for the answer to its risky step, with the microphone open for it. */
    private fun asking(): AssistantService {
        riskyStep(allowed)
        val s = session(); type(s, "delete the timer")
        until("the step is asked") { spokenToTheEnd(); idle(20); UiBus.current is UiState.Approval && StepAsk.current != null && mic(s) && field<Any?>(s, "micFor") === StepAsk.current }
        return s
    }

    /** The phone's voice of the tests ends a line at once or never: this ends it. */
    private fun spokenToTheEnd() { if (Speaker.speaking != null && StepAsk.current != null) Speaker.stop() }

    private fun result(): String { until("the task ends") { !TaskRunner.running }; idle(); return (UiBus.current as UiState.Done).result }

    @Test fun aSpokenYesAllowsTheStep() {
        asking(); say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    /** "yes" as a partial, then an error, allowed the step. */
    @Test fun aPartialYesBeforeAnErrorIsNoYes() {
        val s = asking()
        spoken(); recognizer().triggerOnPartialResults(words("yes"))
        recognizer().triggerOnError(android.speech.SpeechRecognizer.ERROR_SERVER); idle()
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
        say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    /** the "no" came after the wait for a final text, and the partial "yes" had allowed the step. */
    @Test fun aPartialYesDoesNotOutrunTheFinalNo() {
        asking()
        val hearing = recognizer()
        spoken(); hearing.triggerOnPartialResults(words("yes")); hearing.triggerOnEndOfSpeech()
        idle(1_501)
        hearing.triggerOnResults(words("no")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    @Test fun aPartialYesWithoutAnyFinalAllowsNothing() {
        val s = asking()
        repeat(2) {
            until("it listens") { idle(20); mic(s) }
            spoken(); recognizer().triggerOnPartialResults(words("yes")); recognizer().triggerOnEndOfSpeech()
            idle(5_000)
        }
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    @Test fun anEmptyFinalDoesNotMakeThePartialAYes() {
        val s = asking()
        spoken(); recognizer().triggerOnPartialResults(words("yes")); recognizer().triggerOnResults(words("")); idle()
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
    }

    @Test fun aPartialNoStillRefuses() {
        asking()
        recognizer().triggerOnPartialResults(words("no")); recognizer().triggerOnError(android.speech.SpeechRecognizer.ERROR_SERVER); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    /**
     * a yes 30 to 50 dB down, as from another room, allowed the step. The recognizer
     * reported it as loud and sure, as the real one does: only our own look at the raw audio can tell.
     */
    @Test fun aFaintYesIsNoYes() {
        roomLevel = 80 // -52 dBFS, the review's -30 dB
        val s = asking(); say("yes")
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
        say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    /** On the test phone the on-device engine has no model (error 13) and the default service takes over: same rule. */
    @Test fun aFaintYesToTheDefaultServiceIsNoYes() {
        roomLevel = 80
        val s = asking()
        recognizer().triggerOnError(13); idle()
        say("yes")
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
    }

    @Test fun aClearYesToTheDefaultServiceAllowsTheStep() {
        asking()
        recognizer().triggerOnError(13); idle()
        say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    /** Review of this change: a knock at the door made the faint yes after it count as loud. */
    @Test fun noiseBeforeAFaintYesDoesNotMakeItLoud() {
        val l = dev.parachute.android.voice.Loudness()
        for (i in 0 until 200) l.add(if (i in 5..14) 6000.0 else 80.0, i * 20L)
        assertTrue("the knock itself", l.loud(0, 400))
        assertTrue("a faint yes 3 s later", !l.loud(0, 4000))
        assertTrue("a faint yes right after it", !l.loud(320, 1500))
        val both = dev.parachute.android.voice.Loudness()
        // 200 ms of knocking, 600 ms of quiet, a faint "yes" of 400 ms, quiet: all within the last 2.5 s.
        for (i in 0 until 100) both.add(when (i) { in 5..14 -> 6000.0; in 45..64 -> 80.0; else -> 12.0 }, i * 20L)
        assertTrue("the last sound is the faint one", !both.loud(0, 2000))
        // The same in a room with a fan, where a faint "yes" hardly stands out.
        val fan = dev.parachute.android.voice.Loudness()
        for (i in 0 until 140) fan.add(when (i) { in 5..12 -> 2000.0; in 45..64 -> 78.0; else -> 40.0 }, i * 20L)
        assertTrue("the knock is long over", !fan.loud(0, 2100))
        assertTrue("the knock is over", !fan.loud(0, 1680))
        val late = dev.parachute.android.voice.Loudness()
        for (i in 0 until 120) late.add(if (i in 5..20) 6000.0 else 40.0, i * 20L)
        assertTrue("a long pause was set", late.loud(0, 2300, noticedMs = 2_500) && !late.loud(0, 2300))
        val clicks = dev.parachute.android.voice.Loudness()
        for (i in 0 until 100) clicks.add(if (i % 12 == 0) 9000.0 else 80.0, i * 20L)
        assertTrue("clicks far apart", !clicks.loud(0, 2000))
    }

    @Test fun aYesWithNoConfidenceAtAllIsNoYes() {
        val s = asking()
        spoken()
        recognizer().triggerOnResults(words("yes").apply { putFloatArray(android.speech.SpeechRecognizer.CONFIDENCE_SCORES, floatArrayOf(0f)) }); idle()
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
    }

    /** Nobody can tell how loud the yes was: it does not count. */
    @Test fun aYesThatCannotBeMeasuredIsNoYes() {
        dev.parachute.android.voice.VoiceInput.openMic = { throw IllegalStateException("another app has the microphone") }
        val s = asking(); say("yes")
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
    }

    @Test fun aFaintNoIsStillANo() {
        roomLevel = 80
        asking(); say("no")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. You said no"))
    }

    /** The microphone that measures the answer closes with the question. */
    @Test fun theMicrophoneOfAnAnswerIsClosed() {
        asking(); say("yes")
        until("answered") { allowed.isNotEmpty() }
        finishTask()
        until("closed") { room.isNotEmpty() && room.all { it.closed } }
    }

    @Test fun aYesTheRecognizerDoubtsIsNoYes() {
        val s = asking()
        spoken()
        recognizer().triggerOnResults(words("yes").apply { putFloatArray(android.speech.SpeechRecognizer.CONFIDENCE_SCORES, floatArrayOf(0.2f)) }); idle()
        until("it asks again") { idle(20); mic(s) }
        assertTrue("$allowed", allowed.isEmpty())
    }

    @Test fun aPaymentTakesATapAndNoSpokenYes() {
        payment = true
        settings { it.copy(voiceOut = "phone") }
        val s = asking()
        assertTrue((UiBus.current as UiState.Approval).payment)
        say("yes")
        until("it says what is needed") { idle(20); Speaker.lastSaid == TAP }
        until("it listens on, for a no") { spokenToTheEnd(); idle(20); mic(s) }
        say("yes"); spokenToTheEnd(); idle(500)
        assertTrue("$allowed", allowed.isEmpty())
        UiBus.act(UiAction.Answer((UiBus.current as UiState.Approval).id, true))
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    @Test fun aPaymentIsRefusedByASpokenNo() {
        payment = true
        asking(); say("no")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    @Test fun aPartialYesStartsNoPlan() {
        val answers = CopyOnWriteArrayList<JSONObject>()
        planFirst(answers)
        val s = session(); type(s, "open settings")
        until("the plan is asked") { idle(20); dev.parachute.android.assist.PlanCheck.pending && mic(s) }
        recognizer().triggerOnPartialResults(words("yes")); recognizer().triggerOnError(android.speech.SpeechRecognizer.ERROR_SERVER); idle(300)
        assertTrue("$answers", answers.isEmpty())
        until("it listens on") { idle(20); mic(s) }
        say("yes")
        until("answered") { answers.isNotEmpty() }
        assertEquals("yes", answers[0].optString("said"))
    }

    /** It listened again without a word, until the plan's time was up. */
    @Test fun anUnclearAnswerToAPlanIsSaidOnce() {
        settings { it.copy(voiceOut = "phone") }
        planFirst()
        val s = session(); type(s, "open settings")
        until("the plan is asked") { spokenPlan(); idle(20); dev.parachute.android.assist.PlanCheck.pending && mic(s) }
        roomLevel = 80
        s.listenForAnswer(); until("a faint room") { idle(20); mic(s) }
        say("use the light theme")
        until("it says so") { idle(20); Speaker.lastSaid == dev.parachute.android.assist.PlanCheck.NOT_CLEAR }
    }

    private fun spokenPlan() { if (Speaker.speaking != null) Speaker.stop() }

    @Test fun aSpokenNoIsANo() {
        asking(); say("no")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. You said no"))
    }

    /** The refusal ends the task at once: the microphone that opens again must not take its reason off the pill. */
    @Test fun theReasonStaysOnThePillWhileItListensAgain() {
        val s = asking(); say("no")
        until("the task ends") { !TaskRunner.running }
        idle(1_000)
        assertTrue(mic(s))
        assertTrue("${UiBus.current}", UiBus.current is UiState.Done)
    }

    @Test fun silenceIsNoAnswerAndNotANo() {
        asking()
        until("the time is up") { idle(1_000); allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. No answer"))
    }

    @Test fun anUnclearAnswerIsAskedOnceMoreAndThenRefused() {
        val s = asking(); say("the weather is nice")
        until("it asks again") { idle(20); mic(s) }
        assertTrue(allowed.isEmpty())
        say("the weather is nice")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. No answer"))
    }

    @Test fun aYesToTheSecondQuestionCounts() {
        val s = asking(); say("the weather is nice")
        until("it asks again") { idle(20); mic(s) }
        say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    @Test fun theMicrophoneOpensOnlyWhenTheQuestionHasBeenSpoken() {
        settings { it.copy(voiceOut = "phone") }
        riskyStep(allowed)
        val s = session(); type(s, "delete the timer")
        until("the question is spoken") { Speaker.lastSaid == ASKED && StepAsk.current != null }
        idle(2_000)
        // The phone's voice of the tests ends a line at once or never: hold it here.
        setField(Speaker, "speaking", ASKED)
        voice(s).cancel(); s.listenForAnswer(); idle(1_000)
        assertFalse("it would hear itself", mic(s))
        Speaker.stop(); idle(100)
        assertFalse("the room still rings", mic(s))
        idle(500)
        assertTrue(mic(s))
        say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    @Test fun aYesSaidBeforeTheQuestionIsNoAnswer() {
        val ask = java.util.concurrent.CountDownLatch(1)
        riskyStep(allowed)
        val risky = script
        script = { host -> ask.await(20, java.util.concurrent.TimeUnit.SECONDS); risky(host) }
        val s = session(); type(s, "delete the timer")
        until("it listens during the task") { idle(100); mic(s) }
        val early = recognizer()
        ask.countDown()
        until("the step is asked") { UiBus.current is UiState.Approval && StepAsk.current != null }
        early.triggerOnResults(words("yes")); idle(); Thread.sleep(300)
        assertTrue("a yes to something else", allowed.isEmpty())
    }

    @Test fun stopOutranksAYes() {
        asking()
        val hearing = recognizer()
        TaskRunner.stop()
        hearing.triggerOnResults(words("yes")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    @Test fun closingOutranksAYes() {
        asking()
        val hearing = recognizer()
        UiBus.act(UiAction.Dismiss); idle()
        hearing.triggerOnResults(words("yes")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    @Test fun aLongTextCannotBeAllowedBeforeItsEndWasOnShow() {
        longText = true
        val s = asking(); say("yes")
        until("it listens on") { idle(20); mic(s) }
        assertTrue("nobody has read it", allowed.isEmpty())
        UiBus.readable = (UiBus.current as UiState.Approval).id
        say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    @Test fun anAnswerInTheWordsOfTheQuestionIsNoEcho() {
        settings { it.copy(voiceOut = "phone") }
        val s = asking()
        setField(Speaker, "lastSaid", "yes")
        setField(Speaker, "lastSaidEndedAt", android.os.SystemClock.uptimeMillis())
        assertTrue(mic(s)); say("yes")
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    /** What the pill does for a finger on "Delete". */
    private fun tapAllow() { UiBus.act(UiAction.Answer((UiBus.current as UiState.Approval).id, true)); idle() }

    /** The worker had every chance to take the answer. */
    private fun giveTheWorkerTime() = repeat(40) { Thread.sleep(5); idle() }

    /** "Stop" is being said when a finger allows the step: the step waits for the word, and never happens. */
    @Test fun aStopBegunBeforeATapOutranksIt() {
        val s = asking()
        val hearing = recognizer()
        hearing.triggerOnPartialResults(words("sto")); hearing.triggerOnEndOfSpeech(); idle()
        tapAllow(); giveTheWorkerTime()
        assertTrue("the step waits", allowed.isEmpty())
        assertTrue("it hears the word to its end", mic(s))
        assertTrue("the tap is shown as taken: ${UiBus.current}", UiBus.current is UiState.Working)
        hearing.triggerOnResults(words("stop")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertEquals(1, Core.cancelled.size)
    }

    @Test fun aNoBegunBeforeATapOutranksIt() {
        asking()
        val hearing = recognizer()
        hearing.triggerOnPartialResults(words("n")); idle()
        tapAllow()
        hearing.triggerOnResults(words("no")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. You said no"))
    }

    /** What the recognizer's "speech began" does; Robolectric's recognizer cannot say it. */
    private fun beginsToSpeak() {
        val voice = field<Any>(AssistantService.live!!, "voice")
        voice.javaClass.getDeclaredField("speech").apply { isAccessible = true }.setBoolean(voice, true)
    }

    /** The recognizer knows the word and never says that it is over. */
    @Test fun aNoWithoutAnEndIsANo() {
        asking()
        recognizer().triggerOnPartialResults(words("no")); idle()
        tapAllow(); giveTheWorkerTime(); idle(3_100)
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. You said no"))
    }

    /** An engine without partial results, and a transcript slower than the step can wait: the task still stops. */
    @Test fun aStopReadTooLateForTheStepStopsTheTask() {
        riskyStep(allowed)
        val ask = script
        script = { host -> ask(host).also { release.await(20, java.util.concurrent.TimeUnit.SECONDS) } }
        val s = session(); type(s, "delete the timer")
        until("the step is asked") { idle(20); StepAsk.current != null && mic(s) && field<Any?>(s, "micFor") === StepAsk.current }
        val hearing = recognizer()
        beginsToSpeak()
        tapAllow(); giveTheWorkerTime()
        assertTrue("the step waits", allowed.isEmpty())
        idle(3_100)
        until("the step goes on") { allowed.isNotEmpty() }
        assertTrue(TaskRunner.running)
        hearing.triggerOnResults(words("stop")); idle()
        assertTrue("the task is told to stop", TaskRunner.stopping)
        release.countDown()
    }

    /** A slow speech server: the microphone does not wait for it, and its "stop" still counts. */
    @Test fun aSlowTranscriptLeavesNoGapAndStillStops() {
        val server = java.net.ServerSocket(0)
        val answer = java.util.concurrent.CountDownLatch(1)
        kotlin.concurrent.thread(isDaemon = true) {
            runCatching {
                server.accept().use { c ->
                    c.soTimeout = 200
                    val input = c.getInputStream(); val buf = ByteArray(65_536)
                    val head = StringBuilder()
                    while (answer.count > 0) try { val n = input.read(buf); if (n < 0) break; head.append("x") } catch (_: java.net.SocketTimeoutException) { }
                    val body = """{"text":"stop"}"""
                    c.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: ${body.length}\r\nConnection: close\r\n\r\n$body".toByteArray())
                    c.getOutputStream().flush()
                }
            }
        }
        settings { it.copy(voiceIn = "server", speechUrl = "http://127.0.0.1:${server.localPort}/v1") }
        val pcm = ByteArray(64_000) { i -> if (i > 12_800 && i % 2 == 1) (if (i / 40 % 2 == 0) 30 else -30).toByte() else 0 }
        val word = java.io.File(app.filesDir, "word.wav").apply { writeBytes(dev.parachute.android.voice.Capture.wav(pcm)) }
        riskyStep(allowed)
        val ask = script
        script = { host -> ask(host).also { release.await(20, java.util.concurrent.TimeUnit.SECONDS) } }
        val s = session(); type(s, "delete the timer")
        until("the step is asked") { idle(20); StepAsk.current != null }
        AssistantService.testAudio = word; s.listenNow(); idle()
        until("speech began") { idle(20); field<Boolean>(s, "speech") && field<Any?>(s, "micFor") === StepAsk.current }
        tapAllow(); giveTheWorkerTime()
        repeat(160) { idle(20); Thread.sleep(3) } // In steps: the recorder plays its file along.
        until("the step goes on") { idle(20); allowed.isNotEmpty() }
        until("it listens again") { idle(20); mic(s) && field<Any?>(s, "micFor") !is StepAsk.Question }
        assertFalse(TaskRunner.stopping)
        answer.countDown()
        until("the task is told to stop") { idle(20); TaskRunner.stopping }
        release.countDown(); server.close()
    }

    /** Nobody knows what was said: it may have been a stop. */
    @Test fun wordsThatCouldNotBeReadTakeATapBack() {
        asking()
        val hearing = recognizer()
        beginsToSpeak()
        tapAllow(); giveTheWorkerTime()
        hearing.triggerOnError(android.speech.SpeechRecognizer.ERROR_NETWORK); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertTrue(result().startsWith("Not done. No answer"))
    }

    /** A cough: there were no words. */
    @Test fun aNoiseDoesNotTakeATapBack() {
        asking()
        val hearing = recognizer()
        beginsToSpeak()
        tapAllow(); giveTheWorkerTime()
        hearing.triggerOnError(android.speech.SpeechRecognizer.ERROR_NO_MATCH); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    /** The word is there before the worker has seen the tap. */
    @Test fun aStopDeliveredRightAfterTheTapOutranksIt() {
        asking()
        val hearing = recognizer()
        hearing.triggerOnPartialResults(words("sto")); idle()
        UiBus.act(UiAction.Answer((UiBus.current as UiState.Approval).id, true))
        hearing.triggerOnResults(words("stop")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
    }

    @Test fun otherWordsBegunBeforeATapDoNotUndoIt() {
        asking()
        val hearing = recognizer()
        hearing.triggerOnPartialResults(words("the wea")); idle()
        tapAllow(); giveTheWorkerTime()
        assertTrue(allowed.isEmpty())
        hearing.triggerOnResults(words("the weather is nice")); idle()
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    /** Speech that never ends holds the step for three seconds, and the microphone with "stay open" off no longer. */
    @Test fun wordsThatNeverEndKeepNeitherTheStepNorTheMicrophone() {
        settings { it.copy(keepListening = false) }
        riskyStep(allowed)
        val ask = script
        script = { host -> ask(host).also { release.await(20, java.util.concurrent.TimeUnit.SECONDS) } }
        val s = session(); type(s, "delete the timer")
        until("the step is asked") { idle(20); StepAsk.current != null && mic(s) && field<Any?>(s, "micFor") === StepAsk.current }
        recognizer().triggerOnPartialResults(words("sto")); idle()
        tapAllow(); giveTheWorkerTime(); idle(2_900)
        assertTrue(mic(s))
        idle(200)
        assertFalse("nobody may listen now", mic(s))
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
        idle(5_000)
        assertFalse(mic(s))
    }

    /** The same, but what was understood so far is a stop. */
    @Test fun aStopWithoutAnEndIsAStop() {
        asking()
        recognizer().triggerOnPartialResults(words("stop")); idle()
        tapAllow(); giveTheWorkerTime(); idle(3_100)
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(false), allowed)
        assertEquals(1, Core.cancelled.size)
    }

    @Test fun withStayOpenOffTheMicrophoneDoesNotOpenAgainAfterTheAnswer() {
        settings { it.copy(keepListening = false) }
        val s = asking()
        recognizer().triggerOnError(android.speech.SpeechRecognizer.ERROR_NO_MATCH); idle()
        assertFalse(mic(s))
        UiBus.act(UiAction.Answer((UiBus.current as UiState.Approval).id, false)); idle()
        until("the task ends") { !TaskRunner.running }
        repeat(20) { idle(100); assertFalse("after ${it * 100} ms", mic(s)) }
    }

    @Test fun aTapStillAnswers() {
        asking()
        UiBus.act(UiAction.Answer((UiBus.current as UiState.Approval).id, true))
        until("answered") { allowed.isNotEmpty() }
        assertEquals(listOf(true), allowed)
    }

    @Test fun stopIsHeardWhileItWorksAndNothingElseIs() {
        val s = session(); working(s, "first")
        until("it listens") { idle(100); mic(s) }
        val first = ShadowSpeechRecognizer.getLatestSpeechRecognizer()
        say("open the calculator")
        assertTrue(Core.cancelled.isEmpty())
        until("it listens again") { idle(100); mic(s) }
        assertNotSame(first, ShadowSpeechRecognizer.getLatestSpeechRecognizer())
        assertTrue("${UiBus.current}", UiBus.current is UiState.Working)
        say("wait, stop")
        assertEquals(1, Core.cancelled.size)
        assertEquals(listOf("first"), started)
    }

    /** The recording was for a "stop" only; its words come when the task has ended, before the session was told. */
    @Test fun wordsSaidDuringATaskNeverStartOne() {
        for (word in listOf("open the calculator", "stop")) {
            val s = session(); working(s, "first")
            until("it listens") { idle(100); mic(s) }
            val hearing = recognizer()
            hearing.triggerOnPartialResults(words(word)); idle()
            release.countDown()
            val end = System.nanoTime() + 10_000_000_000
            while (TaskRunner.running && System.nanoTime() < end) Thread.sleep(5) // The main thread stands still.
            hearing.triggerOnResults(words(word)); idle(); giveTheWorkerTime()
            assertEquals(word, listOf("first"), started)
            assertTrue(AssistantService.isOpen)
            s.onDestroy(); idle()
            started.clear(); release = java.util.concurrent.CountDownLatch(1)
        }
    }

    @Test fun aBareYesIsNoRequest() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        say("yes")
        assertTrue(started.isEmpty())
        until("it listens on") { idle(100); mic(s) }
    }

    @Test fun withStayOpenOffTheMicrophoneStaysClosedDuringATask() {
        settings { it.copy(keepListening = false) }
        val s = session(); working(s, "first"); idle(2_000)
        assertFalse(mic(s))
    }

    /** The task fails with an offer, and the session listens for the answer. */
    private fun offered(kind: String, question: String): AssistantService {
        script = {
            JSONObject().put("ok", true).put("user_text", "I got stuck.").put("spoken_text", "I got stuck.")
                .put("offer", JSONObject().put("kind", kind).put("question", question))
                .put("outcome", JSONObject().put("ok", false).put("end", "failed").put("summary", "three failed segments"))
        }
        val s = session(); type(s, "first")
        until("it failed") { !TaskRunner.running && started.size == 1 }
        until("it listens") { idle(100); mic(s) }
        return s
    }

    @Test fun yesTriesAgain() {
        offered("try_again", "Want me to try again?"); say("yes")
        until("it runs again") { started.size == 2 }
        assertEquals(listOf("first", "first"), started)
    }

    /** A recognizer that never answers is replaced, so that a "stop" during a task is heard (first-run bug M3). */
    @Test fun aRecognizerThatNeverAnswersIsReplacedDuringATask() {
        val s = session(); working(s, "first")
        until("it listens for a stop") { idle(100); mic(s) }
        val deaf = org.robolectric.shadows.ShadowSpeechRecognizer.getLatestSpeechRecognizer()
        idle(2_100)
        assertTrue("a new one listens", deaf !== org.robolectric.shadows.ShadowSpeechRecognizer.getLatestSpeechRecognizer() && mic(s))
        say("stop")
        assertTrue("the task is told to stop", TaskRunner.stopping)
        finishTask()
    }

    @Test fun aRecognizerThatAnswersIsKept() {
        val s = session(); working(s, "first")
        until("it listens for a stop") { idle(100); mic(s) }
        val first = org.robolectric.shadows.ShadowSpeechRecognizer.getLatestSpeechRecognizer()
        recognizer().triggerOnReadyForSpeech(android.os.Bundle())
        idle(4_000)
        assertTrue(first === org.robolectric.shadows.ShadowSpeechRecognizer.getLatestSpeechRecognizer() && mic(s))
    }

    /** "I can't do that": nothing is asked, and "try again" still runs the same task (first-run bug M4). */
    @Test fun tryAgainAlsoWorksWhenNothingWasAsked() {
        offered("retry", ""); say("yes"); idle(500)
        assertEquals(listOf("first"), started)
        say("try again")
        until("it runs again") { started.size == 2 }
        assertEquals(listOf("first", "first"), started)
    }

    @Test fun aStopClosesWhenNothingWasAsked() {
        for (stop in listOf("stop", "wait, stop")) {
            val s = offered("retry", ""); say(stop)
            until("it closes") { idle(100); !AssistantService.isOpen }
            assertEquals(stop, listOf("first"), started)
            s.onDestroy(); idle(); started.clear()
        }
    }

    @Test fun aNewRequestRunsWhenNothingWasAsked() {
        offered("retry", ""); say("open the calculator")
        until("it runs") { started.size == 2 }
        assertEquals(listOf("first", "open the calculator"), started)
    }

    @Test fun tryAgainIsOnlyForAWhile() {
        offered("retry", "")
        TaskRunner.offer = TaskRunner.offer?.copy(until = 0)
        say("try again")
        until("a request of its own") { started.size == 2 }
        assertEquals("try again", started[1])
    }

    @Test fun aHesitationLeavesTheOfferOpen() {
        val s = offered("try_again", "Want me to try again?")
        val offer = TaskRunner.offer
        s.heardForTest("um"); idle()
        assertEquals(offer, TaskRunner.offer)
        assertFalse(TaskRunner.running)
        idle(300)
        assertTrue("it listens for the answer", mic(s))
    }

    @Test fun noThanksKeepsTheSessionOpen() {
        val s = offered("try_again", "Want me to try again?"); say("no")
        until("it listens") { idle(100); mic(s) }
        assertTrue(AssistantService.isOpen)
        assertEquals(1, started.size)
        say("yes"); idle(500) // The offer is gone: this is no answer to it.
        assertFalse(started.drop(1).contains("first"))
    }

    @Test fun didThatWorkNoOffersAnotherTry() {
        val s = offered("did_it_work", "Did that work?"); say("no")
        until("it listens") { idle(100); mic(s) }
        say("yes")
        until("it runs again") { started.size == 2 }
        assertEquals("first", started[1])
    }

    @Test fun aRequestThatCouldNotStartOfflineIsOfferedAgain() {
        val s = session(); offline(); type(s, "first")
        until("it listens") { idle(100); mic(s) }
        assertTrue("${UiBus.current}", UiBus.current is UiState.Error)
        online(); say("yes")
        until("it runs") { started.size == 1 }
        assertEquals(listOf("first"), started)
    }

    /** The answer "stop" to "Which Anna?" ends it; it is not told to the planner. */
    @Test fun aStopIsNeverTheAnswerToAnOffer() {
        for (kind in listOf("tell", "try_again", "did_it_work")) {
            val s = offered(kind, ""); say("stop")
            until("it listens") { idle(100); mic(s) }
            assertEquals(kind, listOf("first"), started)
            assertEquals(null, TaskRunner.offer)
            assertTrue(AssistantService.isOpen)
            s.onDestroy(); idle(); started.clear()
        }
    }

    @Test fun closingWithdrawsTheOffer() {
        val s = session(); offline(); type(s, "old task"); idle(500)
        assertTrue(TaskRunner.offer != null)
        send(s, AssistantService.ACTION_CLOSE); s.onDestroy(); idle()
        assertEquals(null, TaskRunner.offer)
        online()
        val next = session(); send(next, AssistantService.ACTION_OPEN)
        say("yes"); giveTheWorkerTime()
        assertTrue("$started", started.isEmpty())
    }

    /** "Let me interrupt" is off: the microphone opens when the offer has been spoken. */
    @Test fun anOfflineOfferIsHeardAlsoWithoutInterrupting() {
        settings { it.copy(bargeIn = false) }
        val s = session(); offline(); type(s, "first")
        setField(Speaker, "speaking", "Want me to try again?"); idle(1_000)
        assertFalse(mic(s))
        Speaker.stop(); idle(400)
        assertTrue(mic(s))
        online(); say("yes")
        until("it runs") { started.size == 1 }
    }

    @Test fun withoutTheMicrophoneAProblemStaysAndNothingIsAsked() {
        org.robolectric.Shadows.shadowOf(app).denyPermissions(android.Manifest.permission.RECORD_AUDIO)
        script = {
            JSONObject().put("ok", true).put("offer", JSONObject().put("kind", "try_again").put("question", "Want me to try again?"))
                .put("outcome", JSONObject().put("end", "model_error").put("ok", false).put("summary", "model call failed: HTTP 503"))
        }
        val s = session(); type(s, "typed")
        until("it failed") { !TaskRunner.running && UiBus.current is UiState.Error }
        val before = UiBus.current
        idle(2_000)
        assertEquals(before, UiBus.current)
        assertEquals(null, TaskRunner.offer)
        val opened = generateSequence { org.robolectric.Shadows.shadowOf(app).nextStartedActivity }.toList()
        assertTrue("$opened", opened.none { it.component?.className?.endsWith("TalkActivity") == true })
    }

    /** The session closes while the recording thread is still opening its source. */
    @Test fun closingEndsARecordingThatIsJustStarting() {
        settings { it.copy(voiceIn = "server", speechUrl = "http://127.0.0.1:1/v1") }
        val quiet = java.io.File(app.filesDir, "quiet.wav").apply { writeBytes(dev.parachute.android.voice.Capture.wav(ByteArray(32_000))) }
        val s = session(); AssistantService.testAudio = quiet
        working(s, "first")
        until("it records") { idle(20); recorder() != null }
        val worker = recorder()!!
        assertTrue("ours from the start", field<Any?>(voice(s), "capture") != null)
        AssistantService.close(); s.onDestroy()
        // No time passes on the main thread: only the cancel can end it.
        worker.join(3_000)
        assertFalse(worker.isAlive)
    }
    private fun recorder() = Thread.getAllStackTraces().keys.firstOrNull { it.name == "parachute-listen" && it.isAlive }

    @Test fun aRecordingCancelledBeforeItBeganOpensNothing() {
        var opened = false
        val c = dev.parachute.android.voice.Capture({ opened = true; throw IllegalStateException() })
        c.finish()
        assertEquals(null, c.record())
        assertFalse(opened)
    }

    @Test fun anotherRequestAfterAnOfferIsARequest() {
        offered("try_again", "Want me to try again?"); say("open the calculator")
        until("it runs") { started.size == 2 }
        assertEquals("open the calculator", started[1])
    }

    @Test fun whatItAskedForGoesBackWithTheTask() {
        offered("tell", ""); say("Anna Schmidt")
        until("it runs") { started.size == 2 }
        assertEquals("first\nTHE USER ANSWERED: Anna Schmidt", started[1])
        until("it ends") { !TaskRunner.running }
    }

    /** "Hey Google, open Parachute": the one opening without a touch that Android has. */
    @Test fun openedByGooglesAssistantItListensAtOnce() {
        fun from(app: String?) = android.content.Intent(this.app, MainActivity::class.java).apply { app?.let { putExtra(android.content.Intent.EXTRA_REFERRER_NAME, "android-app://$it") } }
        fun talks(a: MainActivity) = generateSequence { org.robolectric.Shadows.shadowOf(a).nextStartedActivity }.any { it.component == dev.parachute.android.assist.Entry.intent(a, "google").component }
        SettingsStore(app).welcomed = true
        val c = org.robolectric.Robolectric.buildActivity(MainActivity::class.java, from("com.android.launcher3")).create()
        assertFalse(talks(c.get()))
        c.newIntent(from("com.google.android.googlequicksearchbox")); assertTrue(talks(c.get()))
        c.newIntent(from("com.android.launcher3")); assertFalse(talks(c.get()))
        c.destroy()
    }

    /** The app was just started, and the phone connects the accessibility service a moment later. */
    @Test fun openedByGooglesAssistantBeforeAccessibilityIsConnected() {
        SettingsStore(app).welcomed = true
        accessibility(null)
        val secure = android.provider.Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES
        fun talks(): Boolean {
            val i = android.content.Intent(app, MainActivity::class.java).putExtra(android.content.Intent.EXTRA_REFERRER_NAME, "android-app://com.google.android.googlequicksearchbox")
            val c = org.robolectric.Robolectric.buildActivity(MainActivity::class.java, i).create()
            return generateSequence { org.robolectric.Shadows.shadowOf(c.get()).nextStartedActivity }.any { it.component?.className?.endsWith("TalkActivity") == true }.also { c.destroy() }
        }
        assertFalse("switched off: the app shows what is missing", talks())
        android.provider.Settings.Secure.putString(app.contentResolver, secure, android.content.ComponentName(app, access.javaClass).flattenToString())
        assertTrue(talks())
        accessibility(access)
    }

    @Test fun runAgainRunsAllOfTheRequest() {
        val s = session(); working(s, "open the clock\nshow the alarms"); finishTask()
        until("it is kept") { History.last(app, 1).isNotEmpty() }
        val run = History.last(app, 1).single()
        assertEquals("open the clock", run.getString("task"))
        assertEquals("open the clock\nshow the alarms", run.getString("request"))
    }

    @Test fun thatsAllAndStopCloseTheSession() {
        for (word in listOf("that's all", "stop")) {
            val s = session(); send(s, AssistantService.ACTION_OPEN)
            say(word); idle(200)
            assertFalse(word, AssistantService.isOpen)
            assertTrue(started.isEmpty())
            s.onDestroy()
        }
    }
}
