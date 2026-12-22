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
        LinearLayout.LayoutParams(w, h, weight).apply { setMargins(start, top, end, bottom); if (gravity != Gravity.NO_GRAVITY) this.gravity = gravity }

    // ---- text --------------------------------------------------------------------------------------------------

    fun text(c: Context, s: CharSequence, sizeSp: Float, colorId: Int = R.color.on_surface, medium: Boolean = false) = TextView(c).apply {
        text = s
        textSize = sizeSp
        setTextColor(col(c, colorId))
        if (medium) typeface = MEDIUM
        setLineSpacing(0f, 1.12f)
    }

    /** The large screen title: 28 sp regular (spec §6.3). */
    fun display(c: Context, s: CharSequence) = text(c, s, 28f)
    fun headline(c: Context, s: CharSequence) = text(c, s, 22f)
    fun title(c: Context, s: CharSequence) = text(c, s, 16f, medium = true)
    fun body(c: Context, s: CharSequence) = text(c, s, 14f, R.color.on_surface_variant)
    /** A section label: 13 sp medium in the accent, sentence case. */
    fun label(c: Context, s: CharSequence) = text(c, s, 14f, R.color.primary, medium = true)

    /** The label above a group, in line with the screen's title; TalkBack jumps from one to the next. [first]: right under the title. */
    fun section(parent: LinearLayout, s: CharSequence, first: Boolean = false) {
        val c = parent.context
        parent.addView(label(c, s).apply { isAccessibilityHeading = true }, lp(top = dp(c, if (first) 0 else 24), start = dp(c, 8), end = dp(c, 8), bottom = dp(c, 8)))
    }

    /** Supporting text: 14 sp in on_surface at 86 %. */
    fun soft(c: Context, s: CharSequence, sizeSp: Float = 14f) = text(c, s, sizeSp).apply { setTextColor(alpha(col(c, R.color.on_surface), 0.86f)) }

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

    /** [s] with an icon in front, in the text itself, so icon and label are centred together. */
    private fun withIcon(c: Context, icon: Int, color: Int, s: String, sizeDp: Int): CharSequence {
        val d = c.getDrawable(icon)?.mutate() ?: return s
        d.setTint(color)
        d.setBounds(0, 0, dp(c, sizeDp), dp(c, sizeDp))
        return android.text.SpannableString("\u00A0\u2002$s").apply { setSpan(android.text.style.ImageSpan(d, android.text.style.ImageSpan.ALIGN_CENTER), 0, 1, 0) }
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
        if (icon != null) text = withIcon(c, icon, fg, s, 20)
        isClickable = true
        isFocusable = true
        setOnClickListener { onClick() }
    }

    /** The primary button: a filled pill in the palette's primary colour (Material 3 "filled button"). */
    fun filledButton(c: Context, s: String, icon: Int? = null, onClick: () -> Unit) =
        button(c, s, col(c, R.color.primary), col(c, R.color.on_primary), icon, onClick)

    /**
     * A compact pill for the end of a row. [primary]: the one step to take next (filled); the others are tonal, so
     * a screen has one loud button at a time.
     */
    fun smallButton(c: Context, s: String, primary: Boolean = true, onClick: () -> Unit): TextView {
        val bg = col(c, if (primary) R.color.primary else R.color.tonal)
        val fg = col(c, if (primary) R.color.on_primary else R.color.on_tonal)
        return button(c, s, bg, fg, null, onClick).apply {
            // 40 dp to the eye, 48 dp to the finger.
            minHeight = dp(c, 48)
            textSize = 14f
            // The inset background brings its own padding, so the padding is set after it.
            background = android.graphics.drawable.InsetDrawable(pressable(c, bg, 20, fg), 0, dp(c, 4), 0, dp(c, 4))
            setPadding(dp(c, 16), 0, dp(c, 16), 0)
        }
    }

    /**
     * The result of a check as a tinted row: an icon and one or two plain sentences. Hidden until [show] is called.
     * Green when it worked, amber for "do this first", red with the reason and what to do when it failed.
     */
    class Status(c: Context) {
        private val icon = icon(c, R.drawable.ic_l_ok, R.color.ok, 20)
        private val text = text(c, "", 14f, R.color.on_surface)
        val view: LinearLayout = row(c) {
            visibility = View.GONE
            minimumHeight = dp(c, 48)
            setPadding(dp(c, 14), dp(c, 10), dp(c, 14), dp(c, 10))
            addView(icon, lp(dp(c, 20), dp(c, 20)))
            addView(text, lp(0, WRAP, 1f, start = dp(c, 12)))
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        }

        fun show(message: CharSequence, tone: Int, drawable: Int) {
            val c = view.context
            text.text = message
            view.visibility = View.VISIBLE
            view.background = round(alpha(col(c, tone), 0.14f), dp(c, 16).toFloat())
            icon.setImageResource(drawable)
            icon.imageTintList = ColorStateList.valueOf(col(c, tone))
        }

        fun working(message: CharSequence) = show(message, R.color.on_surface_variant, R.drawable.ic_l_pulse)
        fun ok(message: CharSequence) = show(message, R.color.ok, R.drawable.ic_l_ok)
        fun warn(message: CharSequence) = show(message, R.color.warn, R.drawable.ic_l_alert)
        fun bad(message: CharSequence) = show(message, R.color.bad, R.drawable.ic_l_fail)
        fun hide() { view.visibility = View.GONE }
    }

    fun tonalButton(c: Context, s: String, icon: Int? = null, onClick: () -> Unit) =
        button(c, s, col(c, R.color.surface_high), col(c, R.color.on_surface), icon, onClick)

    fun textButton(c: Context, s: String, onClick: () -> Unit) = button(c, s, 0, col(c, R.color.primary), null, onClick)

    /** Greys a button out without changing its size. */
    fun enable(v: View, on: Boolean) {
        // The page's entrance ([enter]) may still be fading the button in: it would undo the grey.
        v.animate().cancel()
        v.translationY = 0f
        v.isEnabled = on
        v.alpha = if (on) 1f else 0.38f
    }

    /** A Material outlined text field: the label sits inside the outline, above the value. */
    fun field(parent: LinearLayout, labelText: String, value: String, hint: String, secret: Boolean = false, helper: String? = null, trailing: View? = null): EditText {
        val c = parent.context
        val e = EditText(c).apply {
            setText(value)
            this.hint = hint
            isSingleLine = true
            textSize = 16f
            setTextColor(col(c, R.color.on_surface))
            setHintTextColor(col(c, R.color.on_surface_variant))
            inputType = if (secret) InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
            else InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
            typeface = Typeface.DEFAULT // A password field would otherwise show its hint in monospace.
            background = null
            setPadding(0, dp(c, 2), 0, 0)
        }
        val label = text(c, labelText, 12f, R.color.primary)
        val inner = column(c) { addView(label); addView(e) }
        // [trailing] (a "Paste" button) sits inside the outline, at the end.
        val box = row(c) {
            setPadding(dp(c, 16), dp(c, 8), dp(c, if (trailing != null) 8 else 16), dp(c, 8))
            minimumHeight = dp(c, 56)
            addView(inner, lp(0, WRAP, 1f))
            if (trailing != null) addView(trailing, lp(WRAP, WRAP, start = dp(c, 8)))
            setOnClickListener { e.requestFocus() }
        }
        fun outline(focused: Boolean) {
            box.background = round(0, dp(c, 8).toFloat(), dp(c, if (focused) 2 else 1), col(c, if (focused) R.color.primary else R.color.outline))
        }
        outline(false)
        e.setOnFocusChangeListener { _, f -> outline(f) }
        parent.addView(box, lp(top = dp(c, 10)))
        if (helper != null) parent.addView(soft(c, helper, 12f), lp(top = dp(c, 4), start = dp(c, 16), end = dp(c, 16)))
        return e
    }

    /**
     * A group of rows: one rounded card whose rows are split by a hairline of the background (spec §6.3).
     * Add rows made by [line], [navRow], [switchRow] or [pad].
     */
    fun group(c: Context, block: LinearLayout.() -> Unit = {}) = column(c) {
        background = round(col(c, R.color.bg), dp(c, 24).toFloat())
        clipToOutline = true
        showDividers = LinearLayout.SHOW_DIVIDER_MIDDLE
        dividerDrawable = GradientDrawable().apply { setSize(1, dp(c, 2)); setColor(0) }
        block()
    }

    /** Free content as one row of a [group]. */
    fun pad(c: Context, block: LinearLayout.() -> Unit) = column(c) {
        setBackgroundColor(col(c, R.color.surface))
        setPadding(dp(c, 16), dp(c, 14), dp(c, 16), dp(c, 16))
        block()
    }

    /**
     * One row of a [group], at least 70 dp: a 24 dp line icon in the accent, a 16 sp title, a 14 sp line under it
     * and something at the right end (a switch, a button, a mark).
     */
    fun line(c: Context, icon: Int?, titleText: CharSequence, sub: CharSequence? = null, trailing: View? = null, iconTint: Int = R.color.primary, onClick: (() -> Unit)? = null) = row(c) {
        minimumHeight = dp(c, 70)
        setPadding(dp(c, 16), dp(c, 11), dp(c, 16), dp(c, 11))
        background = if (onClick != null) RippleDrawable(ColorStateList.valueOf(alpha(col(c, R.color.on_surface), 0.12f)), android.graphics.drawable.ColorDrawable(col(c, R.color.surface)), null)
        else android.graphics.drawable.ColorDrawable(col(c, R.color.surface))
        if (icon != null) addView(icon(c, icon, iconTint), lp(dp(c, 24), dp(c, 24), end = dp(c, 16), start = dp(c, 4)))
        addView(column(c) {
            addView(text(c, titleText, 16f).apply { tag = "title" })
            if (sub != null) addView(soft(c, sub).apply { tag = "sub" }, lp(top = dp(c, 1)))
        }, lp(0, WRAP, 1f, end = dp(c, if (trailing != null) 12 else 0)))
        if (trailing != null) addView(trailing)
        if (onClick != null) setOnClickListener { onClick() }
    }

    /** Title, an optional line under it, and a switch. The whole row toggles. */
    fun switchRow(c: Context, titleText: String, sub: String?, checked: Boolean, icon: Int? = null, onChange: (Boolean) -> Unit): LinearLayout {
        val sw = Toggle(c).apply { isChecked = checked; this.onChange = onChange }
        // To TalkBack and the keyboard the row is one switch, not a button with an unnamed one inside.
        sw.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        sw.isFocusable = false
        return line(c, icon, titleText, sub, sw) { sw.performClick() }.apply {
            accessibilityDelegate = object : View.AccessibilityDelegate() {
                override fun onInitializeAccessibilityNodeInfo(host: View, info: android.view.accessibility.AccessibilityNodeInfo) {
                    super.onInitializeAccessibilityNodeInfo(host, info)
                    info.className = "android.widget.Switch"
                    info.isCheckable = true
                    @Suppress("DEPRECATION")
                    info.isChecked = sw.isChecked
                }
            }
        }
    }

    /** A row that leads somewhere: the arrow at its end tells it from a row that is only read. */
    fun navRow(c: Context, drawable: Int, titleText: String, sub: String, onClick: () -> Unit) =
        line(c, drawable, titleText, sub, chevron(c), onClick = onClick).apply { setPadding(paddingLeft, paddingTop, dp(c, 12), paddingBottom) }

    fun chevron(c: Context): View = icon(c, R.drawable.ic_chevron, R.color.on_surface_variant, 20)

    /** Something to know, not to tap: like [line], but on the page itself and not on a card. */
    fun fact(c: Context, drawable: Int, titleText: String, sub: String) =
        line(c, drawable, titleText, sub, iconTint = R.color.on_surface_variant).apply { background = null; minimumHeight = 0; setPadding(dp(c, 16), dp(c, 6), dp(c, 16), dp(c, 6)) }

    /** A row of choices where one is picked (Material's outlined segmented button). */
    fun segmented(c: Context, options: List<Pair<String, String>>, selected: String, onSelect: (String) -> Unit): LinearLayout {
        val cells = ArrayList<Pair<String, TextView>>()
        fun paint(now: String) = cells.forEach { (id, v) ->
            val on = id == now
            val ink = col(c, if (on) R.color.on_tonal else R.color.on_surface)
            v.setBackgroundColor(if (on) col(c, R.color.tonal) else 0)
            v.setTextColor(ink)
            // The mark says it without colour.
            val name = options.first { it.first == id }.second
            v.text = if (on) withIcon(c, R.drawable.ic_check, ink, name, 18) else name
            v.contentDescription = name
            v.isSelected = on
        }
        return row(c) {
            background = round(0, dp(c, 24).toFloat(), dp(c, 1), col(c, R.color.outline))
            clipToOutline = true
            showDividers = LinearLayout.SHOW_DIVIDER_MIDDLE
            dividerDrawable = GradientDrawable().apply { setSize(dp(c, 1), 1); setColor(col(c, R.color.outline)) }
            for ((id, name) in options) {
                val v = text(c, name, 14f, medium = true).apply {
                    setLineSpacing(0f, 1f) // Extra line space would push the words below the middle.
                    gravity = Gravity.CENTER
                    isSingleLine = true
                    setOnClickListener { paint(id); onSelect(id) }
                }
                cells.add(id to v)
                addView(v, lp(0, dp(c, 48), 1f))
            }
            paint(selected)
            tag = { id: String -> paint(id) }
        }
    }

    /** Marks another choice of a [segmented] row, or none ([id] is empty). */
    @Suppress("UNCHECKED_CAST")
    fun pick(segmented: View, id: String) { (segmented.tag as? (String) -> Unit)?.invoke(id) }

    /** An icon in a tinted circle. */
    fun badge(c: Context, drawable: Int, sizeDp: Int = 40, bgId: Int = R.color.primary_container, fgId: Int = R.color.on_primary_container) = FrameLayout(c).apply {
        background = round(col(c, bgId), dp(c, sizeDp).toFloat())
        addView(ImageView(c).apply {
            setImageResource(drawable)
            imageTintList = ColorStateList.valueOf(col(c, fgId))
        }, FrameLayout.LayoutParams(dp(c, sizeDp * 0.55f), dp(c, sizeDp * 0.55f), Gravity.CENTER))
        layoutParams = LinearLayout.LayoutParams(dp(c, sizeDp), dp(c, sizeDp))
    }

    /** An empty strip as tall as the pill while the pill is shown, and nothing when it is hidden. */
    private fun pillSpace(a: Activity): View = View(a).apply {
        layoutParams = lp(MATCH, 0)
        val states = dev.parachute.android.ui.UiBus.StateListener { state ->
            val h = if (state is dev.parachute.android.ui.UiState.Hidden) 0 else dp(a, 64)
            if (layoutParams.height != h) { layoutParams.height = h; requestLayout() }
        }
        addOnAttachStateChangeListener(object : View.OnAttachStateChangeListener {
            override fun onViewAttachedToWindow(v: View) { dev.parachute.android.ui.UiBus.addStateListener(states) }
            override fun onViewDetachedFromWindow(v: View) { dev.parachute.android.ui.UiBus.removeStateListener(states) }
        })
    }

    // ---- screens -----------------------------------------------------------------------------------------------

    /**
     * A screen: edge to edge, a large title with an optional back arrow and actions, and a scrolling column that
     * stays clear of the system bars and the keyboard. Returns the column to fill.
     */
    fun screen(a: Activity, titleText: String?, back: Boolean = true, leading: (LinearLayout.() -> Unit)? = null, actions: (LinearLayout.() -> Unit)? = null): LinearLayout {
        a.window.setDecorFitsSystemWindows(false)
        // On a wide screen (a phone on its side, a tablet) the lines stay readable: 640 dp at most.
        val side = dp(a, maxOf(0, (a.resources.configuration.screenWidthDp - 640) / 2))
        val content = column(a) { setPadding(dp(a, 16) + side, 0, dp(a, 16) + side, dp(a, 24)) }
        val small = if (titleText == null) null else text(a, titleText, 20f).apply {
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.END
            alpha = 0f
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        }
        val bar = row(a) {
            minimumHeight = dp(a, 56)
            setPadding(dp(a, 4) + side, 0, dp(a, 4) + side, 0)
            if (back) addView(iconButton(a, R.drawable.ic_back, "Back") { a.finishAfterTransition() })
            leading?.invoke(this)
            if (small != null) addView(small, lp(0, WRAP, 1f, start = dp(a, 8), end = dp(a, 8))) else addView(View(a), lp(0, 1, 1f))
            actions?.invoke(this)
        }
        val large = titleText?.let { display(a, it).apply { isAccessibilityHeading = true } }
        val column = column(a) {
            if (large == null) {
                if (back) addView(pillSpace(a))
                addView(bar)
            } else addView(large, lp(top = dp(a, 4), start = dp(a, 24) + side, end = dp(a, 24) + side, bottom = dp(a, 16)))
            addView(content)
        }
        val scroll = ScrollView(a).apply {
            isFillViewport = true
            isVerticalScrollBarEnabled = false
            // Without this, a keyboard or D-pad user sees the whole page tinted: the system's focus highlight on the scroller.
            defaultFocusHighlightEnabled = false
            addView(column)
        }
        // A titled page keeps its bar: the arrow stays in reach, and the title moves into it when the large one has
        // scrolled away. The pill sits at the top of the screen over every app, this one too: while it is shown the
        // bar stands below it.
        val top = if (large == null) scroll else column(a) {
            addView(pillSpace(a))
            addView(bar)
            addView(scroll, lp(MATCH, 0, 1f))
        }
        if (large != null && small != null) scroll.setOnScrollChangeListener { _, _, y, _, _ ->
            val gone = y > large.bottom - dp(a, 8)
            if (gone != (small.tag == true)) {
                small.tag = gone
                if (reduceMotion(a)) small.alpha = if (gone) 1f else 0f else small.animate().alpha(if (gone) 1f else 0f).setDuration(120).start()
                top.setBackgroundColor(if (gone) col(a, R.color.surface) else 0)
                scroll.setBackgroundColor(if (gone) col(a, R.color.bg) else 0)
            }
        }
        top.setOnApplyWindowInsetsListener { v, insets ->
            val bars = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            // Edge to edge at the bottom: the list scrolls under the gesture bar and ends 24 dp above it.
            v.setPadding(bars.left, bars.top, bars.right, 0)
            column.setPadding(column.paddingLeft, column.paddingTop, column.paddingRight, bars.bottom + dp(a, 24))
            insets
        }
        a.setContentView(top)
        return content
    }

    /** Fades and lifts the children in, one after the other. Skipped when motion is reduced. */
    fun enter(parent: ViewGroup) {
        if (reduceMotion(parent.context)) return
        for (i in 0 until parent.childCount) {
            val v = parent.getChildAt(i)
            v.alpha = 0f
            v.translationY = dp(parent.context, 12).toFloat()
            v.animate().alpha(1f).translationY(0f).setStartDelay(15L * minOf(i, 6)).setDuration(200).setInterpolator(android.view.animation.DecelerateInterpolator(1.6f)).start()
        }
    }

    /** Fades between two layouts of [parent] (a row opens or closes). Call it before the change. */
    fun morph(parent: ViewGroup) {
        if (!reduceMotion(parent.context)) android.transition.TransitionManager.beginDelayedTransition(parent, android.transition.AutoTransition().setDuration(180).setOrdering(android.transition.TransitionSet.ORDERING_TOGETHER))
    }

    /** The scroller of the screen [content] belongs to ([screen]). */
    fun scroller(content: View): ScrollView? = generateSequence(content.parent) { it.parent }.filterIsInstance<ScrollView>().firstOrNull()

    /**
     * A run's result as one line for a list: [text] is the core's sentence for the person (`Outcome::user_text`),
     * [summary] the log's words, which only tell here how a run ended. Runs saved by an older version have no [text];
     * their summary is shown, unless it is an order the planner gave itself.
     */
    fun humanResult(ok: Boolean, stopped: Boolean, summary: String, task: String = "", text: String = ""): String {
        val s = summary.trim().removePrefix("nothing was done:").trim()
        val low = s.lowercase()
        val said = text.trim().ifEmpty { if (ok && order(s)) "" else s }
        return when {
            stopped -> "Stopped"
            "plan was not approved" in low || low.startsWith("cancelled") -> "Not done · you cancelled the plan"
            // [text] tells a "no" from no answer; the log's words do not.
            "did not approve" in low && text.trim().startsWith("Not done. No answer") -> "Not done · no answer to " + s.substringAfterLast(": ", "a risky step").replace("click ", "tapping ")
            "did not approve" in low -> "Not done · you said no to " + s.substringAfterLast(": ", "a risky step").replace("click ", "tapping ")
            // A result that only repeats the request says nothing new: "Done" is enough.
            ok && (said.isBlank() || bare(said) == "done" || (bare(task).isNotEmpty() && bare(said) == bare(task))) -> "Done"
            ok -> said.replaceFirstChar { it.uppercase() }
            // In a list one row high, a problem is its headline ("The key was refused"); the pill and Home say the rest.
            Problems.isLine(text.trim()) -> Problems.split(text.trim()).first
            text.isNotBlank() -> "Not done · ${text.trim()}"
            "failed segments" in low -> "Not done · it tried three ways and could not do it"
            s.isBlank() -> "Not done"
            // A problem line ("The key was refused. Check…") is a sentence of its own.
            Problems.isLine(s) -> Problems.split(s).first
            else -> "Not done · " + s.replaceFirstChar { it.lowercase() }
        }
    }

    /** True for a sentence that starts like an order ("Open Display settings ..."): a planner's note, not a result. */
    private fun order(text: String): Boolean =
        text.substringBefore(' ').lowercase() in setOf("open", "navigate", "go", "click", "tap", "press", "type", "enter", "select", "find", "search", "scroll", "swipe", "launch", "switch", "set", "enable", "disable", "turn", "toggle", "use", "wait", "check", "verify")

    /** The words of a sentence without case, punctuation and "the": to see that two lines say the same thing. */
    private fun bare(text: String): String =
        text.lowercase().split(Regex("[^\\p{L}\\p{M}\\p{N}]+")).filter { it.isNotEmpty() && it != "the" }.joinToString(" ")

    /** When a run happened, in a few words: "just now", "5 min ago", "14:05", "Mon 14:05". Null without a time. */
    fun ago(at: Long, now: Long = System.currentTimeMillis()): String? {
        if (at <= 0) return null
        val min = (now - at) / 60_000
        return when {
            min < 1 -> "just now"
            min < 60 -> "$min min ago"
            min < 24 * 60 -> java.text.SimpleDateFormat("HH:mm", java.util.Locale.getDefault()).format(java.util.Date(at))
            else -> java.text.SimpleDateFormat("EEE HH:mm", java.util.Locale.getDefault()).format(java.util.Date(at))
        }
    }

    /** True when the phone's "Remove animations" is on, or the app's own switch. */
    fun reduceMotion(c: Context, settings: AppSettings? = null): Boolean =
        settings?.reduceMotion == true || !ValueAnimator.areAnimatorsEnabled() || dev.parachute.android.ui.Palette.reduceMotion(c)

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
