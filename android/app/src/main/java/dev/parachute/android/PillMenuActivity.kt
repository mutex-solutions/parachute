package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.widget.FrameLayout
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus

/**
 * The pill's own menu: a sheet from the bottom, opened by holding the pill's mark. It gives the ways out of a
 * stuck moment without a trip through the app: Settings, the self-test (no AI), Help, and closing Parachute.
 * A tap outside or Back puts it away.
 */
class PillMenuActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setDecorFitsSystemWindows(false)
        fun go(what: Class<out Activity>) { startActivity(Intent(this, what)); finish() }
        val sheet = Kit.column(this) {
            background = android.graphics.drawable.GradientDrawable().apply {
                setColor(Kit.col(context, R.color.surface))
                val r = dp(context, 28).toFloat()
                cornerRadii = floatArrayOf(r, r, r, r, 0f, 0f, 0f, 0f)
            }
            setPadding(dp(context, 12), dp(context, 12), dp(context, 12), dp(context, 12))
            isClickable = true
            // The handle: this is a sheet, it can be pulled away.
            addView(View(context).apply { background = Kit.round(Kit.alpha(Kit.col(context, R.color.on_surface), 0.3f), dp(context, 2).toFloat()) },
                Kit.lp(dp(context, 32), dp(context, 4), bottom = dp(context, 8), gravity = Gravity.CENTER_HORIZONTAL))
            addView(Kit.text(context, "Parachute", 22f), Kit.lp(top = dp(context, 4), start = dp(context, 16), bottom = dp(context, 8)))
            addView(Kit.navRow(context, R.drawable.ic_l_gear, "Settings", "AI key, voice, safety, appearance") { go(SettingsActivity::class.java) })
            addView(Kit.navRow(context, R.drawable.ic_l_pulse, "Self-test", "Checks this phone, without AI") { go(SelfTestActivity::class.java) })
            addView(Kit.navRow(context, R.drawable.ic_l_help, "Help", "What to say, how to stop it") { go(HelpActivity::class.java) })
            addView(Kit.navRow(context, R.drawable.ic_l_stopc, "Close Parachute", "Puts the pill away and turns the microphone off") { UiBus.act(UiAction.Dismiss); finish() })
        }
        val root = FrameLayout(this).apply {
            setOnClickListener { finish() }
            addView(sheet, FrameLayout.LayoutParams(Kit.MATCH, Kit.WRAP, Gravity.BOTTOM))
            setOnApplyWindowInsetsListener { _, insets ->
                val bars = insets.getInsets(WindowInsets.Type.systemBars())
                sheet.setPadding(dp(context, 12), dp(context, 12), dp(context, 12), dp(context, 12) + bars.bottom)
                insets
            }
        }
        setContentView(root)
        if (!Kit.reduceMotion(this)) {
            sheet.translationY = dp(this, 240).toFloat()
            sheet.animate().translationY(0f).setDuration(260).setInterpolator(android.view.animation.DecelerateInterpolator(1.8f)).start()
        }
    }
}
