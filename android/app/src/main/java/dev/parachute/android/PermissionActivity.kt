package dev.parachute.android

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.widget.FrameLayout
import android.widget.LinearLayout
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.app.Kit
import dev.parachute.android.app.Kit.dp

/**
 * One missing permission, explained: a sheet from the bottom that says what it is for, what to do on the system
 * screen that follows, and leads there. Used after the setup, when a permission is off again or was refused, by
 * Home, the self-test, "Access and shortcuts" and the entry points (which would otherwise close in silence). It goes
 * away by itself once the permission is there.
 */
class PermissionActivity : Activity() {
    private val what get() = intent.getStringExtra(EXTRA_WHAT) ?: MICROPHONE

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setDecorFitsSystemWindows(false)
        val mic = what == MICROPHONE
        val sheet = Kit.column(this) {
            background = android.graphics.drawable.GradientDrawable().apply {
                setColor(Kit.col(context, R.color.surface))
                val r = dp(context, 28).toFloat()
                cornerRadii = floatArrayOf(r, r, r, r, 0f, 0f, 0f, 0f)
            }
            isClickable = true
            addView(Kit.badge(context, if (mic) R.drawable.ic_l_mic else R.drawable.ic_l_access, 56, R.color.tonal, R.color.on_tonal), Kit.lp(dp(context, 56), dp(context, 56), gravity = Gravity.CENTER_HORIZONTAL))
            addView(Kit.text(context, if (mic) "Allow the microphone" else "Turn on accessibility", 24f).apply {
                gravity = Gravity.CENTER
                isAccessibilityHeading = true
            }, Kit.lp(top = dp(context, 16)))
            addView(Kit.soft(context, if (mic) "Parachute needs it to hear you. It is on only while the pill is on screen." else "Parachute needs it to read the screen and tap for you. It does this only while it works on your request.").apply { gravity = Gravity.CENTER }, Kit.lp(top = dp(context, 8), bottom = dp(context, 20)))
            val steps = if (mic) listOf("Tap Permissions, then Microphone", "Choose “Allow only while using the app”")
            else listOf("Tap Parachute in the list", "Turn on “Use Parachute”")
            for ((i, step) in steps.withIndex()) addView(step(i + 1, step), Kit.lp(bottom = dp(context, 12)))
            // Android blocks this switch for apps that did not come from a store.
            val blocked = Kit.column(context) {
                visibility = View.GONE
                addView(Kit.text(context, "If the switch is gray", 16f, medium = true), Kit.lp(top = dp(context, 4), bottom = dp(context, 12)))
                addView(step(1, "Open App info and tap the three dots at the top"), Kit.lp(bottom = dp(context, 12)))
                addView(step(2, "Tap “Allow restricted settings”, then come back"), Kit.lp(bottom = dp(context, 4)))
                addView(Kit.smallButton(context, "Open App info", primary = false) { appInfo() }, Kit.lp(Kit.WRAP, Kit.WRAP, start = dp(context, 44)))
            }
            if (!mic) {
                addView(Kit.textButton(context, "The switch is gray?") {}.apply {
                    textSize = 14f
                    minHeight = dp(context, 48)
                    setPadding(0, 0, dp(context, 16), 0)
                    setOnClickListener { visibility = View.GONE; blocked.visibility = View.VISIBLE }
                }, Kit.lp(Kit.WRAP, Kit.WRAP, start = dp(context, 44)))
                addView(blocked)
            }
            addView(Kit.filledButton(context, if (mic) "Open app settings" else "Open accessibility settings") { go() }, Kit.lp(top = dp(context, 12)))
            addView(Kit.textButton(context, "Not now") { finish() }, Kit.lp(top = dp(context, 4)))
        }
        // A phone on its side is lower than the sheet: it scrolls.
        val scroll = android.widget.ScrollView(this).apply { isVerticalScrollBarEnabled = false; addView(sheet) }
        val root = FrameLayout(this).apply {
            setOnClickListener { finish() }
            addView(scroll, FrameLayout.LayoutParams(Kit.MATCH, Kit.WRAP, Gravity.BOTTOM))
            setOnApplyWindowInsetsListener { v, insets ->
                val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout())
                v.setPadding(bars.left, bars.top, bars.right, 0)
                sheet.setPadding(dp(context, 24), dp(context, 28), dp(context, 24), dp(context, 12) + bars.bottom)
                insets
            }
        }
        setContentView(root)
        if (!Kit.reduceMotion(this) && savedInstanceState == null) {
            scroll.translationY = dp(this, 320).toFloat()
            scroll.animate().translationY(0f).setDuration(280).setInterpolator(android.view.animation.DecelerateInterpolator(1.8f)).start()
        }
    }

    private fun step(number: Int, text: String): LinearLayout = Kit.row(this) {
        addView(Kit.text(context, "$number", 14f, R.color.on_tonal, medium = true).apply {
            gravity = Gravity.CENTER
            setLineSpacing(0f, 1f)
            background = Kit.round(Kit.col(context, R.color.tonal), dp(context, 14).toFloat())
        }, Kit.lp(dp(context, 28), dp(context, 28)))
        addView(Kit.text(context, text, 16f), Kit.lp(0, Kit.WRAP, 1f, start = dp(context, 16)))
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        recreate()
    }

    override fun onResume() {
        super.onResume()
        if (granted(this, what)) finish()
    }

    private fun appInfoIntent() = Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null))

    private fun appInfo() { runCatching { startActivity(appInfoIntent()) } }

    private fun go() {
        val to = if (what == MICROPHONE) appInfoIntent()
        else Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
        if (what == ACCESSIBILITY) {
            // The switch brings the user back here by itself, as in the setup.
            PhoneUseAccessibilityService.onConnected = { service ->
                runCatching { service.startActivity(Intent(service, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
            }
        }
        runCatching { startActivity(to) }
    }

    companion object {
        private const val EXTRA_WHAT = "what"
        const val MICROPHONE = "microphone"
        const val ACCESSIBILITY = "accessibility"

        fun granted(c: Context, what: String): Boolean =
            if (what == MICROPHONE) c.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
            else PhoneUseAccessibilityService.instance != null

        /** Shows the explanation for [what]; the caller has checked that it is missing. */
        fun show(c: Context, what: String) =
            c.startActivity(Intent(c, PermissionActivity::class.java).putExtra(EXTRA_WHAT, what).apply { if (c !is Activity) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) })
    }
}
