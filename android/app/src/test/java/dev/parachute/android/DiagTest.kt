package dev.parachute.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** Release builds never write the user's requests, speech or screen to Logcat. */
class DiagTest {
    @Test fun aReleaseLogsOnlyTheEvent() {
        assertEquals("task started (text)", Diag.message(false, "task started (text)", "task: call Ann, code 4711"))
        assertNull(Diag.message(false, null, "segment 1: open the chat with Ann"))
        assertEquals("task: call Ann", Diag.message(true, "task started (text)", "task: call Ann"))
    }

    /** What a direct Log call may put into its message: codes, counts, times and names of our own. */
    private val harmless = setOf(
        "\${e.javaClass.simpleName}", "\${it.javaClass.simpleName}", "\$NAME", "\$e", "\$uid", "\$status", "\$error", "\$engine", "\$showFlags",
        "\${whole.length}", "\${it.length}", "\$wait", "\${intent?.getStringExtra(EXTRA_SOURCE) ?: \"?\"}",
        "\${marks.joinToString(\",\")}", "\${android.os.SystemClock.uptimeMillis() - started}",
    )

    @Test fun directLogCallsHoldNoFreeText() {
        val sources = File("src/main/java").walk().filter { it.extension == "kt" && it.name != "Diag.kt" }.toList()
        assertTrue("run from android/app", sources.size > 20)
        val bad = sources.flatMap { f ->
            f.readLines().mapIndexedNotNull { i, line ->
                val call = Regex("""\bLog\.[vdiwe]\(([^,]+), (.*)""").find(line) ?: return@mapIndexedNotNull null
                val message = call.groupValues[2]
                val parts = Regex("""\$\{[^}]*\}|\$\w+""").findAll(message).map { it.value }
                if (message.startsWith("\"") && parts.all { it in harmless }) null else "${f.name}:${i + 1}: ${line.trim()}"
            }
        }
        assertTrue("log these through Diag:\n" + bad.joinToString("\n"), bad.isEmpty())
    }
}
