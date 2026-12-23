package dev.parachute.android

import android.content.pm.ActivityInfo
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.TextView
import dev.parachute.android.app.Kit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.Robolectric
import org.robolectric.Shadows.shadowOf
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Home's typed draft and its list of recent requests; the self-test page. */
class HomeTest : AppTest() {
    private val history get() = File(app.filesDir, "runs.jsonl")
    private fun run(task: String, at: Long = 1) = JSONObject().put("task", task).put("ok", true).put("text", "Done.").put("at", at).toString()

    private fun home() = Robolectric.buildActivity(MainActivity::class.java).setup().also { idle(100) }

    private fun texts(v: View): List<String> = when (v) {
        is TextView -> listOf(v.text.toString())
        is ViewGroup -> (0 until v.childCount).flatMap { texts(v.getChildAt(it)) }
        else -> emptyList()
    }

    /** The requests under Recent. The list may be read on a worker thread. */
    private fun recent(expect: Int): List<String> {
        val a = home().get()
        val names = { texts(field<View>(a, "recent")).filter { it.startsWith("Open") || it.startsWith("Search") || it.startsWith("Create") } }
        runCatching { until("$expect rows") { names().size == expect } }
        return names()
    }

    @Test fun oneBrokenLineDoesNotEmptyRecent() {
        history.writeText(run("Open a") + "\n{\"task\":\"Open b\",\"ok\":tr\n" + run("Open c") + "\n")
        assertEquals(listOf("Open c", "Open a"), recent(2))
    }

    @Test fun requestsThatDifferInASignAreTwoRequests() {
        history.writeText(listOf("Search for C++", "Search for C#", "Create a folder June-2", "Create a folder June2").joinToString("\n") { run(it) } + "\n")
        assertEquals(listOf("Create a folder June2", "Create a folder June-2", "Search for C#"), recent(3))
    }

    @Test fun theSameRequestIsListedOnce() {
        history.writeText(listOf("Open clock", "open  Clock", "Open notes").joinToString("\n") { run(it) } + "\n")
        assertEquals(2, recent(2).size)
    }

    @Test fun theHistoryDoesNotGrowWithoutEnd() {
        history.writeText((0 until 4_000).joinToString("\n") { run("Open app $it ".padEnd(2_000, 'x')) } + "\n")
        val s = session(); type(s, "Open the last one")
        until("started") { started.isNotEmpty() }; finishTask()
        until("trimmed, ${history.length()} bytes") { history.length() < 1_000_000 }
        assertEquals("Open the last one", JSONObject(history.readLines().last()).getString("task"))
    }

    @Test fun answersInOtherScriptsAreShown() {
        assertEquals("火曜日です。", Kit.humanResult(true, false, "", "今日は何曜日？", "火曜日です。"))
        assertEquals("Done", Kit.humanResult(true, false, "", "Open the clock", "Open clock."))
    }

    @Test fun aDraftSurvivesARotation() {
        val c = home()
        field<EditText>(c.get(), "task").setText("Open Files and show the Audio folder")
        c.recreate(); idle(100)
        assertEquals("Open Files and show the Audio folder", field<EditText>(c.get(), "task").text.toString())
    }

    @Test fun aRequestTypedWhileBusyIsKept() {
        val s = session(); working(s, "first")
        val a = home().get()
        field<EditText>(a, "task").setText("second")
        a.javaClass.getDeclaredMethod("runTyped").apply { isAccessible = true }.invoke(a); idle(100)
        assertEquals("second", field<EditText>(a, "task").text.toString())
    }

    @Test fun rotatingDoesNotRestartTheSelfTest() {
        val info = app.packageManager.getActivityInfo(android.content.ComponentName(app, SelfTestActivity::class.java), 0)
        val rotation = ActivityInfo.CONFIG_ORIENTATION or ActivityInfo.CONFIG_SCREEN_SIZE or ActivityInfo.CONFIG_SMALLEST_SCREEN_SIZE or ActivityInfo.CONFIG_SCREEN_LAYOUT
        assertEquals(rotation, info.configChanges and rotation)
    }

    @Test fun aSelfTestThatWasLeftDoesNothingMore() {
        val asked = java.util.concurrent.CopyOnWriteArrayList<String>()
        val old = Core.run
        Core.run = { h, r -> asked.add(JSONObject(r).getString("op")); old(h, r) }
        val go = CountDownLatch(1); val inside = CountDownLatch(1)
        Core.version = { if (Thread.currentThread().name == "parachute-selftest") { inside.countDown(); go.await(10, TimeUnit.SECONDS) }; "parachute-android test" }
        val c = Robolectric.buildActivity(SelfTestActivity::class.java).setup()
        val a = c.get()
        a.javaClass.getDeclaredMethod("run", List::class.java).apply { isAccessible = true }.invoke(a, (0..7).toList())
        assertTrue(inside.await(5, TimeUnit.SECONDS))
        while (shadowOf(app).nextStartedActivity != null) Unit
        c.pause().stop().destroy()
        go.countDown()
        until("the worker ends") { Thread.getAllStackTraces().keys.none { it.name == "parachute-selftest" } }
        idle(1_000)
        assertNull(shadowOf(app).nextStartedActivity)
        assertEquals(emptyList<String>(), asked.filter { it == "do" || it == "tree" })
    }
}
