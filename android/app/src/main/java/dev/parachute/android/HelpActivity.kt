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
        topic(root, R.drawable.ic_assistant, "Open it",
            "Long-press the power button or swipe up from a bottom corner (when Parachute is your digital assistant).",
            "Or tap the Parachute tile in Quick Settings, the Talk shortcut on the app icon, or the big button in the app.",
            "A pill appears at the top and stays over every app until you close it.")
        topic(root, R.drawable.ic_mic, "Talk to it",
            "Just say what you want: “Turn on dark theme”, “Open Maps and find coffee nearby”, “Set an alarm for 7”.",
            "When it finishes, it listens again. No need to tap for the next request.",
            "Start talking while it speaks and it stops to listen.")
        topic(root, R.drawable.ic_stop, "Stop it",
            "Tap Stop on the pill, or Stop in the notification. It stops within one step.",
            "The glowing edge of the screen means Parachute is in charge. When the glow is gone, the phone is yours.",
            "Tap the pill's close button to dismiss Parachute; the microphone is then off.")
        topic(root, R.drawable.ic_check_circle, "What it asks first",
            "Sending, paying, deleting and similar steps wait for your Allow on the pill.",
            "With “Ask before starting” on (Settings → Plan check), it also tells you its plan and waits for a yes.")
        topic(root, R.drawable.ic_key, "Your data",
            "The screen text of the app it works in and your request go to the model you set up, with your key, straight from this phone.",
            "Keys are stored encrypted with the Android Keystore. There is no Parachute account and no Parachute server.")
        topic(root, R.drawable.ic_warn, "When something is off",
            "Run the self-test: it checks the microphone, the voice and screen control without any AI.",
            "“Turn on the accessibility service”: Android turns it off after an update or a crash. Turn it on again in Settings → Accessibility.",
            "The model does not answer: use “Test the model” in Settings; check the key, the model id and the base URL.")
        root.addView(Kit.tonalButton(this, "Run the self-test", R.drawable.ic_play) { startActivity(Intent(this, SelfTestActivity::class.java)) }, Kit.lp(top = dp(this, 20)))
        root.addView(Kit.textButton(this, "Documentation and source code") {
            runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(DOCS))) }
        }, Kit.lp(top = dp(this, 4)))
        Kit.enter(root)
    }

    private fun topic(root: LinearLayout, icon: Int, title: String, vararg lines: String) {
        root.addView(Kit.card(this) {
            addView(Kit.row(context) {
                addView(Kit.badge(context, icon))
                addView(Kit.text(context, title, 18f, medium = true), Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 14)))
            })
            for (line in lines) addView(Kit.body(context, line).apply { textSize = 15f }, Kit.lp(top = dp(context, 10)))
        }, Kit.lp(bottom = dp(this, 12)))
    }

    private companion object {
        const val DOCS = "https://github.com/mutex-solutions/parachute"
    }
}
