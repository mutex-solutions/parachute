package dev.parachute.android.app

import android.animation.ValueAnimator
import android.app.Activity
import android.app.UiModeManager
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.RippleDrawable
import android.os.Build
import android.provider.Settings
import android.text.InputType
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import dev.parachute.android.AppSettings
import dev.parachute.android.R

/**
 * The app's small widget kit: Material You shapes and colours on plain Views (no AndroidX, no Compose; why is in
 * LAB/reports/android-app.md). Colours come from the colors.xml files under res/, which map to the phone's dynamic
 * palette on Android 12+ and to the brand's Dusk palette before it. Sizes are in dp.
 */
object Kit {
    fun dp(c: Context, v: Number): Int = (v.toFloat() * c.resources.displayMetrics.density + 0.5f).toInt()
    fun col(c: Context, id: Int): Int = c.getColor(id)
    fun alpha(color: Int, a: Float): Int = (color and 0x00FFFFFF) or ((a * 255).toInt().coerceIn(0, 255) shl 24)

    private val MEDIUM: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)

    fun round(color: Int, radiusPx: Float, stroke: Int = 0, strokeColor: Int = 0) = GradientDrawable().apply {
        setColor(color)
        cornerRadius = radiusPx
        if (stroke > 0) setStroke(stroke, strokeColor)
    }

    /** A rounded background that ripples when pressed. */
    fun pressable(c: Context, color: Int, radiusDp: Number, rippleOn: Int = col(c, R.color.on_surface)): RippleDrawable {
        val r = dp(c, radiusDp).toFloat()
        return RippleDrawable(ColorStateList.valueOf(alpha(rippleOn, 0.14f)), round(color, r), round(0xFFFFFFFF.toInt(), r))
    }

    val WRAP = ViewGroup.LayoutParams.WRAP_CONTENT
    val MATCH = ViewGroup.LayoutParams.MATCH_PARENT

    fun lp(w: Int = MATCH, h: Int = WRAP, weight: Float = 0f, top: Int = 0, start: Int = 0, end: Int = 0, bottom: Int = 0, gravity: Int = Gravity.NO_GRAVITY) =
        LinearLayout.LayoutParams(w, h, weight).apply { setMargins(start, top, end, bottom); this.gravity = gravity }

    // ---- text --------------------------------------------------------------------------------------------------

    fun text(c: Context, s: CharSequence, sizeSp: Float, colorId: Int = R.color.on_surface, medium: Boolean = false) = TextView(c).apply {
        text = s
        textSize = sizeSp
        setTextColor(col(c, colorId))
        if (medium) typeface = MEDIUM
        setLineSpacing(0f, 1.12f)
    }

    /** The large screen title: 26 sp regular (spec §6.3). */
    fun display(c: Context, s: CharSequence) = text(c, s, 26f)
    fun headline(c: Context, s: CharSequence) = text(c, s, 22f)
    fun title(c: Context, s: CharSequence) = text(c, s, 16f, medium = true)
    fun body(c: Context, s: CharSequence) = text(c, s, 14f, R.color.on_surface_variant)
    fun label(c: Context, s: CharSequence) = text(c, s, 12f, R.color.primary, medium = true).apply { letterSpacing = 0.04f }

    // ---- containers --------------------------------------------------------------------------------------------

    fun column(c: Context, block: LinearLayout.() -> Unit = {}) = LinearLayout(c).apply { orientation = LinearLayout.VERTICAL; block() }
    fun row(c: Context, block: LinearLayout.() -> Unit = {}) = LinearLayout(c).apply { orientation = LinearLayout.HORIZONTAL; gravity = Gravity.CENTER_VERTICAL; block() }

    /** A grouped card, radius 24 (spec §6.3). */
    fun card(c: Context, padDp: Int = 20, colorId: Int = R.color.surface, block: LinearLayout.() -> Unit = {}) = column(c) {
        background = round(col(c, colorId), dp(c, 24).toFloat())
        setPadding(dp(c, padDp), dp(c, padDp), dp(c, padDp), dp(c, padDp))
        clipToOutline = true
        block()
    }

    fun space(c: Context, hDp: Int) = View(c).apply { layoutParams = LinearLayout.LayoutParams(1, dp(c, hDp)) }

    fun divider(c: Context) = View(c).apply {
        setBackgroundColor(alpha(col(c, R.color.on_surface), 0.08f))
        layoutParams = lp(MATCH, dp(c, 1), top = dp(c, 14), bottom = dp(c, 14))
    }

    // ---- controls ----------------------------------------------------------------------------------------------

    fun icon(c: Context, drawable: Int, tintId: Int = R.color.on_surface, sizeDp: Int = 24) = ImageView(c).apply {
        setImageResource(drawable)
        imageTintList = ColorStateList.valueOf(col(c, tintId))
        layoutParams = LinearLayout.LayoutParams(dp(c, sizeDp), dp(c, sizeDp))
    }

    fun iconButton(c: Context, drawable: Int, description: String, tintId: Int = R.color.on_surface, onClick: () -> Unit) = ImageView(c).apply {
        setImageResource(drawable)
        imageTintList = ColorStateList.valueOf(col(c, tintId))
        contentDescription = description
        val p = dp(c, 12)
        setPadding(p, p, p, p)
        background = pressable(c, 0, 24)
        layoutParams = LinearLayout.LayoutParams(dp(c, 48), dp(c, 48))
        setOnClickListener { onClick() }
    }

    private fun button(c: Context, s: String, bg: Int, fg: Int, icon: Int?, onClick: () -> Unit) = TextView(c).apply {
        text = s
        textSize = 15f
        typeface = MEDIUM
        setTextColor(fg)
        gravity = Gravity.CENTER
        isSingleLine = true
        ellipsize = TextUtils.TruncateAt.END
        minHeight = dp(c, 52)
        setPadding(dp(c, 24), 0, dp(c, 24), 0)
        background = pressable(c, bg, 26, fg)
        if (icon != null) c.getDrawable(icon)?.mutate()?.let { d ->
            // The icon sits in the text, so icon and label are centred together.
            d.setTint(fg)
            d.setBounds(0, 0, dp(c, 20), dp(c, 20))
            text = android.text.SpannableString("\u00A0\u2002$s").apply { setSpan(android.text.style.ImageSpan(d, android.text.style.ImageSpan.ALIGN_CENTER), 0, 1, 0) }
        }
        isClickable = true
        isFocusable = true
        setOnClickListener { onClick() }
    }

    /** The primary button: a filled pill in on_surface with the text in the background colour (spec §6.3). */
    fun filledButton(c: Context, s: String, icon: Int? = null, onClick: () -> Unit) =
        button(c, s, col(c, R.color.on_surface), col(c, R.color.bg), icon, onClick)

    /** A compact button for the end of a row. */
    fun smallButton(c: Context, s: String, onClick: () -> Unit) =
        button(c, s, col(c, R.color.primary_container), col(c, R.color.on_primary_container), null, onClick).apply {
            minHeight = dp(c, 40)
            textSize = 14f
            setPadding(dp(c, 18), 0, dp(c, 18), 0)
            background = pressable(c, col(c, R.color.primary_container), 20, col(c, R.color.on_primary_container))
        }

    fun tonalButton(c: Context, s: String, icon: Int? = null, onClick: () -> Unit) =
        button(c, s, col(c, R.color.primary_container), col(c, R.color.on_primary_container), icon, onClick)

    fun textButton(c: Context, s: String, onClick: () -> Unit) = button(c, s, 0, col(c, R.color.primary), null, onClick)

    /** Greys a button out without changing its size. */
    fun enable(v: View, on: Boolean) { v.isEnabled = on; v.alpha = if (on) 1f else 0.38f }

    /** A labelled text field on a filled well. */
    fun field(parent: LinearLayout, labelText: String, value: String, hint: String, secret: Boolean = false, helper: String? = null): EditText {
        val c = parent.context
        parent.addView(text(c, labelText, 13f, R.color.on_surface_variant, medium = true), lp(top = dp(c, 14)))
        val e = EditText(c).apply {
            setText(value)
            this.hint = hint
            isSingleLine = true
            textSize = 15f
            setTextColor(col(c, R.color.on_surface))
            setHintTextColor(alpha(col(c, R.color.on_surface_variant), 0.6f))
            inputType = if (secret) InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            typeface = Typeface.DEFAULT // A password field would otherwise show its hint in monospace.
            background = round(col(c, R.color.surface_high), dp(c, 14).toFloat())
            setPadding(dp(c, 16), dp(c, 14), dp(c, 16), dp(c, 14))
        }
        parent.addView(e, lp(top = dp(c, 6)))
        if (helper != null) parent.addView(text(c, helper, 12f, R.color.on_surface_variant), lp(top = dp(c, 4), start = dp(c, 4)))
        return e
    }

    /** Title, an optional line under it, and a switch. The whole row toggles. */
    fun switchRow(c: Context, titleText: String, sub: String?, checked: Boolean, onChange: (Boolean) -> Unit): LinearLayout {
        val sw = Toggle(c).apply { isChecked = checked; this.onChange = onChange }
        return row(c) {
            minimumHeight = dp(c, 64)
            setPadding(0, dp(c, 8), 0, dp(c, 8))
            addView(column(c) {
                addView(text(c, titleText, 15f, medium = true))
                if (sub != null) addView(text(c, sub, 13f, R.color.on_surface_variant), lp(top = dp(c, 2)))
            }, lp(0, WRAP, 1f, end = dp(c, 12)))
            addView(sw)
            setOnClickListener { sw.performClick() }
        }
    }

    /** A row of choices where one is picked (Material's segmented button). */
    fun segmented(c: Context, options: List<Pair<String, String>>, selected: String, onSelect: (String) -> Unit): LinearLayout {
        val cells = ArrayList<Pair<String, TextView>>()
        fun paint(now: String) = cells.forEach { (id, v) ->
            val on = id == now
            v.background = pressable(c, if (on) col(c, R.color.primary_container) else 0, 20)
            v.setTextColor(col(c, if (on) R.color.on_primary_container else R.color.on_surface_variant))
        }
        return row(c) {
            background = round(col(c, R.color.surface_high), dp(c, 24).toFloat())
            setPadding(dp(c, 4), dp(c, 4), dp(c, 4), dp(c, 4))
            for ((id, name) in options) {
                val v = text(c, name, 14f, medium = true).apply {
                    gravity = Gravity.CENTER
                    minHeight = dp(c, 40)
                    isSingleLine = true
                    setOnClickListener { paint(id); onSelect(id) }
                }
                cells.add(id to v)
                addView(v, lp(0, WRAP, 1f))
            }
            paint(selected)
        }
    }

    /** An icon in a tinted circle. */
    fun badge(c: Context, drawable: Int, sizeDp: Int = 40, bgId: Int = R.color.primary_container, fgId: Int = R.color.on_primary_container) = FrameLayout(c).apply {
        background = round(col(c, bgId), dp(c, sizeDp).toFloat())
        addView(ImageView(c).apply {
            setImageResource(drawable)
            imageTintList = ColorStateList.valueOf(col(c, fgId))
        }, FrameLayout.LayoutParams(dp(c, sizeDp * 0.5f), dp(c, sizeDp * 0.5f), Gravity.CENTER))
        layoutParams = LinearLayout.LayoutParams(dp(c, sizeDp), dp(c, sizeDp))
    }

    /** A row that leads somewhere: icon, title, a line under it, chevron. */
    fun navRow(c: Context, drawable: Int, titleText: String, sub: String, onClick: () -> Unit) = row(c) {
        minimumHeight = dp(c, 72)
        setPadding(dp(c, 16), dp(c, 12), dp(c, 12), dp(c, 12))
        background = pressable(c, 0, 20)
        addView(badge(c, drawable))
        addView(column(c) {
            addView(text(c, titleText, 15f, medium = true))
            addView(text(c, sub, 13f, R.color.on_surface_variant), lp(top = dp(c, 2)))
        }, lp(0, WRAP, 1f, start = dp(c, 16), end = dp(c, 8)))
        addView(icon(c, R.drawable.ic_chevron, R.color.on_surface_variant))
        setOnClickListener { onClick() }
    }

    // ---- screens -----------------------------------------------------------------------------------------------

    /**
     * A screen: edge to edge, a large title with an optional back arrow and actions, and a scrolling column that
     * stays clear of the system bars and the keyboard. Returns the column to fill.
     */
    fun screen(a: Activity, titleText: String?, back: Boolean = true, leading: (LinearLayout.() -> Unit)? = null, actions: (LinearLayout.() -> Unit)? = null): LinearLayout {
        a.window.setDecorFitsSystemWindows(false)
        val content = column(a) { setPadding(dp(a, 16), 0, dp(a, 16), dp(a, 24)) }
        val bar = row(a) {
            minimumHeight = dp(a, 64)
            setPadding(dp(a, 4), 0, dp(a, 4), 0)
            if (back) addView(iconButton(a, R.drawable.ic_back, "Back") { a.finishAfterTransition() })
            leading?.invoke(this)
            addView(View(a), lp(0, 1, 1f))
            actions?.invoke(this)
        }
        val column = column(a) {
            addView(bar)
            if (titleText != null) addView(display(a, titleText), lp(top = dp(a, 4), start = dp(a, 24), end = dp(a, 24), bottom = dp(a, 16)))
            addView(content)
        }
        val scroll = ScrollView(a).apply {
            isFillViewport = true
            isVerticalScrollBarEnabled = false
            addView(column)
        }
        scroll.setOnApplyWindowInsetsListener { v, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            v.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }
        a.setContentView(scroll)
        return content
    }

    /** Fades and lifts the children in, one after the other. Skipped when motion is reduced. */
    fun enter(parent: ViewGroup) {
        if (reduceMotion(parent.context)) return
        for (i in 0 until parent.childCount) {
            val v = parent.getChildAt(i)
            v.alpha = 0f
            v.translationY = dp(parent.context, 16).toFloat()
            v.animate().alpha(1f).translationY(0f).setStartDelay(40L * i).setDuration(320).setInterpolator(android.view.animation.DecelerateInterpolator(1.6f)).start()
        }
    }

    /** True when the phone's "Remove animations" is on, or the app's own switch. */
    fun reduceMotion(c: Context, settings: AppSettings? = null): Boolean =
        settings?.reduceMotion == true || !ValueAnimator.areAnimatorsEnabled() ||
            Settings.Global.getFloat(c.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f

    /** Applies the Look setting ("system", "light", "dark") to the whole app. Android 12+; older phones follow the system. */
    fun applyTheme(c: Context, theme: String) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return
        val mode = when (theme) {
            "light" -> UiModeManager.MODE_NIGHT_NO
            "dark" -> UiModeManager.MODE_NIGHT_YES
            else -> UiModeManager.MODE_NIGHT_AUTO
        }
        runCatching { c.getSystemService(UiModeManager::class.java).setApplicationNightMode(mode) }
    }
}
