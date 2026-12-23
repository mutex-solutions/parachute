package dev.parachute.android

import com.phoneuse.screen.Bounds
import com.phoneuse.screen.UiNode
import com.phoneuse.service.IdleWaiter
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import dev.parachute.android.voice.Capture
import dev.parachute.android.voice.PcmSource
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Small parts: the wait after an action, the recorder, the pill's bus, the recognizer's fallback, the risky card. */
class PartsTest : AppTest() {
    @Test fun typedTextCountsAsAChange() {
        val w = IdleWaiter { 0L }
        val before = w.revision
        w.onEvent("com.example.notes", 0x10 /* TYPE_VIEW_TEXT_CHANGED */, 7, "android.widget.EditText")
        assertEquals(before + 1, w.revision)
    }

    /** Loud frames at [loud], quiet ones elsewhere, 20 ms each. */
    private class Frames(val loud: Set<Int>, val count: Int) : PcmSource {
        private var n = 0
        override fun read(frame: ShortArray): Int {
            if (n >= count) return 0
            frame.fill(if (n++ in loud) 6000 else 0)
            return frame.size
        }
        override fun close() = Unit
    }

    @Test fun clicksDoNotCountAsSpeech() {
        // Two clicks long before 260 ms of sound: less than the 300 ms that make a sentence.
        assertNull(Capture({ Frames(setOf(20, 23) + (70 until 83), 200) }).record())
    }

    @Test fun aShortWordIsHeard() {
        assertTrue(Capture({ Frames((70 until 86).toSet(), 200) }).record() != null)
    }

    @Test fun aListenerThatLeftHearsNothing() {
        val seen = ArrayList<UiState>()
        val l = UiBus.StateListener { seen.add(it) }
        UiBus.addStateListener(l); UiBus.removeStateListener(l); idle()
        assertEquals(emptyList<UiState>(), seen)
    }

    @Test fun aNewListenerSeesTheStatesInOrder() {
        UiBus.publish(UiState.Hidden); idle()
        val seen = ArrayList<UiState>()
        val l = UiBus.StateListener { seen.add(it) }
        val work = UiState.Working("a", "", 0, 0)
        UiBus.addStateListener(l); UiBus.publish(UiState.Idle); UiBus.publish(work); idle()
        UiBus.removeStateListener(l)
        assertEquals(listOf(UiState.Hidden, UiState.Idle, work), seen)
    }

    @Test fun theOldEnginesTimerLeavesTheNewOneAlone() {
        val s = session(); send(s, AssistantService.ACTION_OPEN)
        val onDevice = recognizer()
        onDevice.triggerOnEndOfSpeech(); onDevice.triggerOnError(android.speech.SpeechRecognizer.ERROR_SERVER); idle(100)
        val fallback = recognizer()
        idle(1_600)
        fallback.triggerOnResults(words("open notes"))
        until("the request runs") { "open notes" in started }
    }

    private fun node(path: List<Int>, text: String?, bounds: Bounds, clickable: Boolean = false, className: String = "android.widget.TextView") =
        UiNode(1, path, className, text, null, null, null, bounds, clickable = clickable)

    /** Two rows, each with its own "Delete". */
    private val twoRows = listOf(
        node(listOf(0), null, Bounds(0, 0, 1000, 100), className = "android.widget.LinearLayout"),
        node(listOf(0, 0), "Budget", Bounds(0, 0, 500, 100)),
        node(listOf(0, 1), "Delete", Bounds(800, 0, 1000, 100), true, "android.widget.Button"),
        node(listOf(1), null, Bounds(0, 100, 1000, 200), className = "android.widget.LinearLayout"),
        node(listOf(1, 0), "Holiday photos", Bounds(0, 100, 500, 200)),
        node(listOf(1, 1), "Delete", Bounds(800, 100, 1000, 200), true, "android.widget.Button"),
    )

    @Test fun aQuestionNamesTheRowThatIsActedOn() {
        val host = AndroidHost()
        setField(host, "nodes", twoRows); setField(host, "gen", 7L)
        host.call("aim", """{"gen":7,"id":5}""")
        val s = host.subject("Delete")!!
        assertEquals("Holiday photos", s.name)
        assertEquals(100, s.bounds.top)
    }

    @Test fun aQuestionNamesNoRowWhenItCouldBeEither() {
        val host = AndroidHost()
        setField(host, "nodes", twoRows); setField(host, "gen", 7L)
        assertNull(host.subject("Delete"))
        setField(host, "nodes", twoRows.take(3))
        assertEquals("Budget", host.subject("Delete")?.name)
    }
}
