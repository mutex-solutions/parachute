package dev.parachute.android

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.io.RandomAccessFile

/** The finished tasks, one JSON object per line in files/runs.jsonl, newest last. Old ones are dropped by size. */
object History {
    private const val MAX_BYTES = 800_000L
    private const val KEEP_BYTES = 400_000L

    private fun file(c: Context) = File(c.filesDir, "runs.jsonl")

    @Synchronized
    fun add(c: Context, run: JSONObject) {
        val f = file(c)
        f.appendText(run.toString() + "\n")
        if (f.length() <= MAX_BYTES) return
        // Written beside it and swapped in: a crash half way leaves the old file.
        val kept = File(f.path + ".new")
        kept.writeText(tail(f).joinToString("") { it + "\n" })
        if (!kept.renameTo(f)) kept.delete()
    }

    /** The last runs, newest first. A line that cannot be read (cut off by a crash) is left out, not the others. */
    @Synchronized
    fun last(c: Context, count: Int): List<JSONObject> =
        runCatching { tail(file(c)) }.getOrDefault(emptyList()).takeLast(count).reversed().mapNotNull { runCatching { JSONObject(it) }.getOrNull() }

    /** The whole lines in the last [KEEP_BYTES] of [f]; at least the last one, however long. */
    private fun tail(f: File): List<String> = RandomAccessFile(f, "r").use { r ->
        val from = (r.length() - KEEP_BYTES).coerceAtLeast(0)
        r.seek(from)
        val bytes = ByteArray((r.length() - from).toInt())
        r.readFully(bytes)
        val lines = String(bytes, Charsets.UTF_8).split('\n').filter { it.isNotBlank() }
        when {
            from == 0L -> lines
            lines.size > 1 -> lines.drop(1) // The first one is most likely cut.
            else -> f.readLines().takeLast(1)
        }
    }
}
