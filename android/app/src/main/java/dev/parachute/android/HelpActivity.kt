package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.LinearLayout
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp

/** Help: how to open, talk to and stop Parachute, what it may do, and where to look when something is off. */
class HelpActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val root = Kit.screen(this, "Help")
        topic(root, R.drawable.ic_l_assist, "Open Parachute",
            "Hold the power button, or tap the Parachute tile in Quick Settings.",
            "In the app, tap the big button.",
            "The pill at the top stays over your apps until you close it.")
        topic(root, R.drawable.ic_l_mic, "Talk to Parachute",
            "Say what you want: “Turn on dark theme”, “Set an alarm for 7”, “Open Maps and find coffee nearby”.",
            "When it is done, it listens for the next request.",
            "Start talking while it speaks, and it stops to listen.")
        topic(root, R.drawable.ic_l_stopc, "Stop Parachute",
            "Tap Stop on the pill or in the notification.",
            "A glow around the screen means Parachute is working. No glow: the phone is yours.",
            "Tap ✕ on the pill to close Parachute. The microphone is then off.")
        topic(root, R.drawable.ic_l_shield, "What it asks first",
            "Parachute asks before risky steps, such as sending, paying, deleting or calling. No answer means no.",
            "To see the steps of every request first, turn on “Show me the plan first” in Settings.")
        topic(root, R.drawable.ic_l_lock, "Your data",
            "Your request and the text on the screen go straight from this phone to the AI provider you chose. Parachute has no account and no server.",
            "If you choose ElevenLabs or your own speech server, your voice and the replies go there too. With a Jev key, the request and the screen text go to TypeSafe for the check.",
            "Your keys are stored encrypted on this phone.")
        topic(root, R.drawable.ic_l_alert, "When something is wrong",
            "It cannot act: Android sometimes turns accessibility off after an update. Home says so; tap the big button to fix it.",
            "The AI does not answer: open Settings and tap “Save and test”.",
            "Anything else: run the self-test.")
        root.addView(Kit.group(this) {
            addView(Kit.navRow(context, R.drawable.ic_l_pulse, "Run the self-test", "Checks this phone, without AI") { startActivity(Intent(context, SelfTestActivity::class.java)) })
            addView(Kit.navRow(context, R.drawable.ic_l_docs, "Read the docs", "mutex.solutions/docs/parachute") { browse(DOCS) })
            addView(Kit.navRow(context, R.drawable.ic_l_code, "Report a problem", "Opens the project’s issue page") { browse(ISSUES) })
            addView(Kit.navRow(context, R.drawable.ic_l_info, "Open-source licences", "The code in this app and who wrote it") { startActivity(Intent(context, LicensesActivity::class.java)) })
        }, Kit.lp(top = dp(this, 8)))
        Kit.enter(root)
    }

    /** Opens a page in the browser. A phone without one: nothing happens, not a crash. */
    private fun browse(url: String) { runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) } }

    private fun topic(root: LinearLayout, icon: Int, title: String, vararg lines: String) {
        root.addView(Kit.card(this, padDp = 16) {
            addView(Kit.row(context) {
                addView(Kit.icon(context, icon, R.color.primary), Kit.lp(dp(context, 24), dp(context, 24), start = dp(context, 4)))
                addView(Kit.text(context, title, 16f, medium = true).apply { isAccessibilityHeading = true }, Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 16)))
            })
            for (line in lines) addView(Kit.soft(context, line), Kit.lp(top = dp(context, 8), start = dp(context, 44)))
        }, Kit.lp(bottom = dp(this, 8)))
    }

    private companion object {
        const val DOCS = "https://mutex.solutions/docs/parachute/start/android/"
        const val ISSUES = "https://github.com/mutex-solutions/parachute/issues"
    }
}
