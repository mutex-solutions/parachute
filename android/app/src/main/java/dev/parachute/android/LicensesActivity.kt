package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.widget.ArrayAdapter
import android.widget.ListView
import android.widget.TextView
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp

/**
 * The licences and notices of the code in this app, from the APK's assets/licenses/ (android/build.sh puts them
 * there). Without an extra it lists the files; with [EXTRA_FILE] it shows one.
 */
class LicensesActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val files = assets.list(DIR).orEmpty().toList()
        val file = intent.getStringExtra(EXTRA_FILE)
        if (file != null && file in files) show(file) else list(files)
    }

    private fun list(files: List<String>) {
        val root = Kit.screen(this, "Open-source licences")
        root.addView(Kit.group(this) {
            for ((file, title, sub) in KNOWN) if (file in files) {
                addView(Kit.navRow(context, R.drawable.ic_l_info, title, sub) {
                    startActivity(Intent(context, LicensesActivity::class.java).putExtra(EXTRA_FILE, file))
                })
            }
        })
        Kit.enter(root)
    }

    /** One paragraph per list row: the texts are long, and only what is on the screen is laid out. */
    private fun show(file: String) {
        val paragraphs = assets.open("$DIR/$file").bufferedReader().use { it.readText() }
            .split(Regex("\n\\s*\n")).map(::unwrap).filter { it.isNotBlank() }
        window.setDecorFitsSystemWindows(false)
        val list = ListView(this).apply {
            divider = null
            selector = android.graphics.drawable.ColorDrawable(0)
            clipToPadding = false
            adapter = object : ArrayAdapter<String>(context, 0, paragraphs) {
                override fun getView(position: Int, old: View?, parent: ViewGroup): View =
                    (old as? TextView ?: Kit.soft(context, "", 13f).apply { setPadding(dp(context, 24), dp(context, 6), dp(context, 24), dp(context, 6)) })
                        .also { it.text = getItem(position) }
            }
        }
        val column = Kit.column(this) {
            addView(Kit.row(context) {
                minimumHeight = dp(context, 56)
                setPadding(dp(context, 4), 0, dp(context, 16), 0)
                addView(Kit.iconButton(context, R.drawable.ic_back, "Back") { finishAfterTransition() })
                addView(Kit.title(context, KNOWN.firstOrNull { it.first == file }?.second ?: file), Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 8)))
            })
            addView(list, Kit.lp(Kit.MATCH, 0, 1f))
        }
        column.setOnApplyWindowInsetsListener { v, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
            v.setPadding(bars.left, bars.top, bars.right, 0)
            list.setPadding(0, 0, 0, bars.bottom + dp(this, 24))
            insets
        }
        setContentView(column)
    }

    /** The texts are wrapped for a terminal. A full line runs on into the next one, so the phone can wrap it itself. */
    private fun unwrap(paragraph: String): String {
        val out = StringBuilder()
        var full = false
        for (line in paragraph.lines().map { it.trim() }.filter { it.isNotEmpty() && !it.all { c -> c == '=' || c == '-' } }) {
            val starts = line.startsWith("- ") || line.startsWith("Copyright")
            if (out.isNotEmpty()) out.append(if (full && !starts) ' ' else '\n')
            out.append(line)
            full = line.length >= FULL_LINE
        }
        return out.toString()
    }

    private companion object {
        /** A line at least this long was cut by the wrapping, not by its writer. */
        const val FULL_LINE = 55
        const val DIR = "licenses"
        const val EXTRA_FILE = "file"

        /** File, title, what it covers. */
        val KNOWN = listOf(
            Triple("LICENSE", "Parachute", "Apache License 2.0"),
            Triple("NOTICE", "Notices", "Projects whose code or ideas are in Parachute"),
            Triple("LICENSE-OpenPhoneUse", "OpenPhoneUse", "Screen reading and control · MIT License"),
            Triple("THIRD-PARTY-LICENSES", "Rust libraries", "The libraries in the app's core, with their licences"),
        )
    }
}
