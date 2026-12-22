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
        topic(root, R.drawable.ic_l_assist, "Open it",
            "Long-press the power button or swipe up from a bottom corner (when Parachute is your digital assistant).",
            "Or tap the Parachute tile in Quick Settings, the Talk shortcut on the app icon, or the big button in the app.",
            "A pill appears at the top and stays over every app until you close it.")
        topic(root, R.drawable.ic_l_mic, "Talk to it",
            "Just say what you want: “Turn on dark theme”, “Open Maps and find coffee nearby”, “Set an alarm for 7”.",
            "When it finishes, it listens again. No need to tap for the next request.",
            "Start talking while it speaks and it stops to listen.")
        topic(root, R.drawable.ic_l_stopc, "Stop it",
            "Tap Stop on the pill, or Stop in the notification. It stops within one step.",
            "The glowing edge of the screen means Parachute is in charge. When the glow is gone, the phone is yours.",
            "Tap the pill's close button to dismiss Parachute; the microphone is then off.")
        topic(root, R.drawable.ic_l_shield, "What it asks first",
            "Sending, paying, deleting and similar steps wait for your answer on the pill. No answer means it is not done.",
            "With “Check the plan with me first” on (Settings), it also shows its plan and waits for your “start”.")
        topic(root, R.drawable.ic_l_lock, "Your data",
            "The screen text of the app it works in and your request go to the model you set up, with your key, straight from this phone.",
            "Keys are stored encrypted with the Android Keystore. There is no Parachute account and no Parachute server.")
        topic(root, R.drawable.ic_l_alert, "When something is off",
            "Hold the canopy on the pill: a menu opens with Settings, the self-test, Help and Close.",
            "Run the self-test: it checks the microphone, the voice and screen control without any AI.",
            "“Turn on the accessibility service”: Android turns it off after an update or a crash. Turn it on again in Settings → Accessibility.",
            "The AI does not answer: use “Save and test” in Settings → AI model and key. It says in plain words what is wrong.")
        root.addView(Kit.tonalButton(this, "Run the self-test") { startActivity(Intent(this, SelfTestActivity::class.java)) }, Kit.lp(top = dp(this, 20)))
        root.addView(Kit.textButton(this, "Documentation and source code") {
            runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(DOCS))) }
        }, Kit.lp(top = dp(this, 4)))
        root.addView(Kit.textButton(this, "Open-source licences") { startActivity(Intent(this, LicensesActivity::class.java)) }, Kit.lp(top = dp(this, 4)))
        Kit.enter(root)
    }

    private fun topic(root: LinearLayout, icon: Int, title: String, vararg lines: String) {
        root.addView(Kit.card(this, padDp = 16) {
            addView(Kit.row(context) {
                addView(Kit.icon(context, icon, R.color.primary), Kit.lp(dp(context, 24), dp(context, 24), start = dp(context, 4)))
                addView(Kit.text(context, title, 16f, medium = true), Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 16)))
            })
            for (line in lines) addView(Kit.soft(context, line), Kit.lp(top = dp(context, 8), start = dp(context, 44)))
        }, Kit.lp(bottom = dp(this, 8)))
    }

    private companion object {
        const val DOCS = "https://github.com/mutex-solutions/parachute"
    }
}
