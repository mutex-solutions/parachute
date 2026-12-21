package dev.parachute.android

import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import com.phoneuse.service.PhoneUseAccessibilityService
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * What Parachute draws over other apps while a task runs: a Stop chip, and the question before a risky step.
 * Both are accessibility-overlay windows of the service, so they need no extra permission and the screen reader
 * of the agent leaves them out (the vendored tree reader skips that window type). Main thread only, except
 * [askBlocking].
 */
object Overlay {
    private const val ASK_TIMEOUT_S = 90L
    private val main = Handler(Looper.getMainLooper())
    private var chip: View? = null
    private var question: View? = null
    private var answer: ((Boolean) -> Unit)? = null

    private fun service() = PhoneUseAccessibilityService.instance
    private fun wm(c: Context) = c.getSystemService(Context.WINDOW_SERVICE) as WindowManager
    private fun dp(c: Context, v: Int) = (v * c.resources.displayMetrics.density).toInt()
    private fun round(color: Int, radius: Float) = GradientDrawable().apply { setColor(color); cornerRadius = radius }

    /** A small chip over the status bar, where it covers nothing an app needs. */
    fun showStop(onStop: () -> Unit) {
        val s = service() ?: return
        hide()
        val view = TextView(s).apply {
            text = "■  Stop Parachute"
            setTextColor(Color.WHITE)
            textSize = 13f
            typeface = Typeface.DEFAULT_BOLD
            background = round(0xE6C62828.toInt(), dp(s, 14).toFloat())
            setPadding(dp(s, 14), dp(s, 5), dp(s, 14), dp(s, 5))
            setOnClickListener { onStop() }
        }
        val p = WindowManager.LayoutParams(
            WindowManager.LayoutParams.WRAP_CONTENT, WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.CENTER_HORIZONTAL
            y = dp(s, 4)
            title = "Parachute stop"
        }
        if (runCatching { wm(s).addView(view, p) }.isSuccess) chip = view
    }

    /** Removes the chip and any open question (answered no). */
    fun hide() {
        cancelAsk()
        chip?.let { v -> runCatching { wm(v.context).removeView(v) } }
        chip = null
    }

    /** Closes an open question with no. */
    fun cancelAsk() {
        answer?.invoke(false)
    }

    /**
     * Asks the user about a risky step and waits for the tap. Call from the task thread. No service, no answer
     * within [ASK_TIMEOUT_S] seconds, or Stop all mean no: a risky step is never approved by default.
     */
    fun askBlocking(what: String): Boolean {
        val latch = CountDownLatch(1)
        var approved = false
        main.post {
            ask(what) { yes ->
                approved = yes
                latch.countDown()
            }
        }
        if (!latch.await(ASK_TIMEOUT_S, TimeUnit.SECONDS)) {
            main.post { cancelAsk() }
            latch.await(2, TimeUnit.SECONDS)
        }
        return approved
    }

    private fun ask(what: String, done: (Boolean) -> Unit) {
        val s = service()
        if (s == null) {
            done(false)
            return
        }
        cancelAsk()
        val card = LinearLayout(s).apply {
            orientation = LinearLayout.VERTICAL
            background = round(0xFF1E1E1E.toInt(), dp(s, 20).toFloat())
            setPadding(dp(s, 22), dp(s, 20), dp(s, 22), dp(s, 16))
        }
        card.addView(TextView(s).apply {
            text = "Parachute needs your OK"
            setTextColor(Color.WHITE)
            textSize = 19f
            typeface = Typeface.DEFAULT_BOLD
        })
        card.addView(TextView(s).apply {
            text = "It wants to: $what"
            setTextColor(0xFFE0E0E0.toInt())
            textSize = 16f
            setPadding(0, dp(s, 10), 0, dp(s, 16))
        })
        val buttons = LinearLayout(s).apply { gravity = Gravity.END }
        fun button(label: String, color: Int, yes: Boolean) = Button(s).apply {
            text = label
            isAllCaps = false
            setTextColor(Color.WHITE)
            background = round(color, dp(s, 12).toFloat())
            setOnClickListener { answer?.invoke(yes) }
            layoutParams = LinearLayout.LayoutParams(0, dp(s, 52), 1f).apply { marginStart = dp(s, 6); marginEnd = dp(s, 6) }
        }
        buttons.addView(button("Don't allow", 0xFF424242.toInt(), false))
        buttons.addView(button("Allow", 0xFF2E7D32.toInt(), true))
        card.addView(buttons)
        // A dimmed full-screen layer under the card takes every other touch while the question is open.
        val root = LinearLayout(s).apply {
            gravity = Gravity.CENTER
            setBackgroundColor(0x99000000.toInt())
            setPadding(dp(s, 20), 0, dp(s, 20), 0)
            isClickable = true
            addView(card, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }
        val p = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT,
        ).apply { title = "Parachute question" }
        if (runCatching { wm(s).addView(root, p) }.isFailure) {
            done(false)
            return
        }
        question = root
        answer = { yes ->
            answer = null
            question?.let { v -> runCatching { wm(v.context).removeView(v) } }
            question = null
            done(yes)
        }
    }
}
