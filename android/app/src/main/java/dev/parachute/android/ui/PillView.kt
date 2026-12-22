package dev.parachute.android.ui

import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.os.SystemClock
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.view.ViewGroup
import android.view.WindowInsets
import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

/**
 * The pill: Parachute's one object on screen, at the top centre under the status bar. It draws every [UiState]
 * and grows in place between them on springs (design/tokens.md sections 3, 6 and 7). The view is the root of a
 * window across the top of the screen that never takes touches (so the pill can move and glow freely without the
 * window resizing every frame); touches reach it through the small touch window that [Overlay] keeps exactly
 * over the pill and that asks [hitAt] what was tapped.
 *
 * Layers, bottom to top: the body (here), the smoke and shadow ([DriftView], a child), then rim, mark, text and
 * controls (here, after the child).
 */
internal class PillView(context: Context) : ViewGroup(context) {
    /** A tappable part: [rect] is in pixels from the pill's top-left corner at its final size. */
    class Hit(val id: Int, val rect: RectF, val action: UiAction)

    private enum class Kind { IDLE, LISTENING, HEARD, PLAN, WORKING, APPROVAL, DONE, ERROR }
    private enum class Glyph { CANOPY, LISTEN, THINK, WORK, CHECK, BANG, RING }
    private enum class Control { NONE, CLOSE, STOP }

    /** One state laid out: sizes, texts and tappable parts. Built once per state change, drawn every frame. */
    private class Scene(
        val kind: Kind, val state: UiState,
        val w: Float, val h: Float, val radius: Float, val headerH: Float,
        val glyph: Glyph, val glyphColor: Int,
        val title: StaticLayout?, val sub: StaticLayout?, val subText: String,
        val control: Control,
        val body: StaticLayout?, val bodyWell: Boolean,
        val buttons: List<Pair<String, Boolean>>,
        val hits: List<Hit>,
        val preset: DriftPreset,
        /** The height of the header row's text block. */
        val textH: Float,
    ) {
        val born = SystemClock.uptimeMillis()
        var subBorn = 0L
    }

    val drift = DriftView(context)
    /** Called when the pill's final rectangle changes, so the touch window can follow. */
    var onTargetChanged: (() -> Unit)? = null
    /** Called when dark/light, the wallpaper palette or the screen's shape changed. */
    var onConfigured: (() -> Unit)? = null
    private var lastWidth = 0

    private var palette = Palette(context)
    private val dp = resources.displayMetrics.density
    private val sp = dp * resources.configuration.fontScale
    private var topInset = 0

    private val titlePaint = text(14f, MEDIUM)
    private val subPaint = text(12f, REGULAR)
    private val metaPaint = text(12f, REGULAR).apply { fontFeatureSettings = "tnum"; textAlign = Paint.Align.RIGHT }
    private val askPaint = text(16f, MEDIUM)
    private val bodyPaint = text(14f, REGULAR)
    private val monoPaint = text(14f, Typeface.MONOSPACE)
    private val buttonPaint = text(14f, MEDIUM).apply { textAlign = Paint.Align.CENTER }
    private val ringPaint = text(12f, MEDIUM).apply { fontFeatureSettings = "tnum"; textAlign = Paint.Align.CENTER }
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND }
    private val path = Path()
    private val clip = Path()
    private val rect = RectF()
    private val tmp = RectF()

    private var scene: Scene? = null
    private var previous: Scene? = null
    private var swapAt = 0L
    private val wSpring = Spring(0f, 273f, 0.80f)
    private val hSpring = Spring(0f, 273f, 0.80f)
    private val corner = Spring(0f, 273f, 0.80f)
    private val pop = Spring(0f, 439f, 0.62f)
    private val glyphPop = Spring(1f, 439f, 0.62f)
    private var shown = false
    private var opacity = 0f
    private var hiding = false
    private var hideAt = 0L
    private var onGone: (() -> Unit)? = null
    private var openedAt = 0L
    private var shakeAt = 0L
    private var approvalShownAt = 0L
    private var lastFrame = 0L
    private var pressed = -1

    init {
        setWillNotDraw(false)
        addView(drift)
    }

    private fun text(size: Float, face: Typeface) = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textSize = size * sp; typeface = face }

    /** Where the status bar or camera cutout ends. */
    fun setTopInset(px: Int) {
        if (px == topInset) return
        topInset = px
        onTargetChanged?.invoke()
        invalidate()
    }

    fun reloadPalette() {
        palette = Palette(context)
        drift.palette = palette
        scene?.let { scene = build(it.state) }
        invalidate()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
        setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), MeasureSpec.getSize(heightMeasureSpec))

    override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
        val bars = insets.getInsetsIgnoringVisibility(WindowInsets.Type.statusBars()).top
        setTopInset(maxOf(bars, insets.displayCutout?.safeInsetTop ?: 0))
        return insets
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        onConfigured?.invoke()
        reloadPalette()
        requestLayout()
    }

    /** How much of the screen's top the pill needs right now, in pixels: its final rectangle plus halo and shadow. */
    fun neededHeight(): Int = targetBounds().bottom + ((DriftView.HALO_DP + 14) * dp).toInt()

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        drift.place(r - l, b - t)
        if (changed && r - l != lastWidth) { lastWidth = r - l; scene?.let { show(it.state) } }
    }

    // ---------------------------------------------------------------- states

    /** Draws [state]. Hidden and ActingAt are not the pill's business; [Overlay] handles them. */
    fun show(state: UiState) {
        val next = build(state) ?: return
        val old = scene
        val reduce = Palette.reduceMotion(context)
        hiding = false
        onGone = null
        if (!shown) {
            shown = true
            openedAt = SystemClock.uptimeMillis()
            wSpring.snap(next.w); hSpring.snap(next.h); corner.snap(next.radius)
            pop.snap(if (reduce) 1f else 0f); pop.target = 1f
            opacity = if (reduce) 1f else 0f
            lastFrame = 0L
        } else if (old != null && old.kind != next.kind) {
            previous = old
            swapAt = SystemClock.uptimeMillis()
            if (next.kind == Kind.ERROR && !reduce) shakeAt = swapAt
            if (next.glyph == Glyph.CHECK && !reduce) glyphPop.snap(0.3f)
            glyphPop.target = 1f
        } else if (old != null) {
            next.subBorn = if (old.subText != next.subText) SystemClock.uptimeMillis() else old.subBorn
        }
        if (next.kind == Kind.APPROVAL && old?.state != state) approvalShownAt = SystemClock.uptimeMillis()
        scene = next
        wSpring.target = next.w; hSpring.target = next.h; corner.target = next.radius
        if (reduce) { wSpring.snap(next.w); hSpring.snap(next.h); corner.snap(next.radius) }
        if (state is UiState.Listening) drift.driver.raw = state.level.coerceIn(0f, 1f) else drift.driver.raw = 0f
        if (old == null || old.w != next.w || old.h != next.h) onTargetChanged?.invoke()
        invalidate()
    }

    /** Fades the pill away, then calls [gone]. */
    fun hide(gone: () -> Unit) {
        if (!shown) { gone(); return }
        hiding = true
        hideAt = SystemClock.uptimeMillis()
        onGone = gone
        invalidate()
    }

    val visible: Boolean get() = shown

    /** The pill's final rectangle on the screen, in pixels (the touch window sits exactly here). */
    fun targetBounds(): Rect {
        val s = scene ?: return Rect()
        val left = ((measuredWidthOrStage() - s.w) / 2f).toInt()
        val top = topInset + (TOP_GAP_DP * dp).toInt()
        return Rect(left, top, left + ceil(s.w).toInt(), top + ceil(s.h).toInt())
    }

    private fun measuredWidthOrStage() = if (getWidth() > 0) getWidth() else resources.displayMetrics.widthPixels

    /** What is under ([x], [y]), measured from the top-left corner of [targetBounds]. Controls win over the body. */
    fun hitAt(x: Float, y: Float): Hit? = scene?.hits?.firstOrNull { it.rect.contains(x, y) }

    fun setPressed(id: Int) { if (pressed != id) { pressed = id; invalidate() } }

    private fun build(state: UiState): Scene? {
        val screen = measuredWidthOrStage().toFloat()
        val maxRow = screen - 32 * dp
        val cardW = min(screen - 24 * dp, 400 * dp)
        return when (state) {
            is UiState.Idle -> row(Kind.IDLE, state, "Tap to talk", null, Glyph.CANOPY, Control.CLOSE, UiAction.Dismiss, UiAction.TapToTalk, 164 * dp, maxRow, 1, DriftPreset.IDLE)
            is UiState.Listening -> row(
                Kind.LISTENING, state, state.partial.trim().ifEmpty { "Listening" }, null, Glyph.LISTEN, Control.CLOSE, UiAction.Dismiss,
                UiAction.TapToTalk, 236 * dp, maxRow, 1, DriftPreset.LISTEN, TextUtils.TruncateAt.START,
            )
            is UiState.Heard -> row(Kind.HEARD, state, "“${state.text.trim()}”", null, Glyph.THINK, Control.CLOSE, UiAction.Dismiss, null, 260 * dp, maxRow, 2, DriftPreset.HEARD)
            is UiState.Working -> row(
                Kind.WORKING, state, state.title.trim().ifEmpty { "Working" }, state.step.trim().ifEmpty { null }, Glyph.WORK, Control.STOP,
                UiAction.Stop, null, 260 * dp, maxRow, 1, DriftPreset.WORK,
            )
            is UiState.Done -> row(
                Kind.DONE, state, state.result.trim().ifEmpty { if (state.ok) "Done" else "Not finished" }, null,
                if (state.ok) Glyph.CHECK else Glyph.BANG, Control.CLOSE, UiAction.Dismiss, UiAction.TapToTalk, 260 * dp, maxRow, 3,
                if (state.ok) DriftPreset.DONE else DriftPreset.ERROR,
            )
            is UiState.Error -> row(Kind.ERROR, state, state.message.trim().ifEmpty { "Something went wrong" }, null, Glyph.BANG, Control.CLOSE, UiAction.Dismiss, UiAction.TapToTalk, 260 * dp, maxRow, 3, DriftPreset.ERROR)
            is UiState.Plan -> card(
                Kind.PLAN, state, "Here’s the plan", Glyph.CANOPY, Control.CLOSE, UiAction.PlanAnswer(false), state.summary.trim(), false,
                "Cancel" to UiAction.PlanAnswer(false), "Okay" to UiAction.PlanAnswer(true), cardW, DriftPreset.ASK,
            )
            is UiState.Approval -> card(
                Kind.APPROVAL, state, "Allow this?", Glyph.RING, Control.STOP, UiAction.Stop, state.action.trim(), true,
                "Don’t allow" to UiAction.Answer(state.id, false), "Allow" to UiAction.Answer(state.id, true), cardW, DriftPreset.APPROVE,
            )
            else -> null
        }
    }

    private fun lay(text: CharSequence, p: TextPaint, w: Float, lines: Int, at: TextUtils.TruncateAt = TextUtils.TruncateAt.END): StaticLayout =
        StaticLayout.Builder.obtain(text, 0, text.length, p, max(ceil(w).toInt(), 1))
            .setMaxLines(lines).setEllipsize(at).setIncludePad(false).build()

    /** A one-row pill: mark, text (one to three lines), an optional second line, meta and one round control. */
    private fun row(
        kind: Kind, state: UiState, title: String, sub: String?, glyph: Glyph, control: Control, controlAction: UiAction,
        bodyAction: UiAction?, minW: Float, maxW: Float, lines: Int, preset: DriftPreset,
        at: TextUtils.TruncateAt = TextUtils.TruncateAt.END,
    ): Scene {
        val left = TEXT_X_DP * dp
        val meta = if (kind == Kind.WORKING) META_W_DP * dp + 12 * dp else 0f
        val right = meta + 8 * dp + CONTROL_DP * dp + PAD_DP * dp
        val room = maxW - left - right
        val wanted = max(Layout.getDesiredWidth(title, titlePaint), if (sub != null) Layout.getDesiredWidth(sub, subPaint) else 0f)
        val textW = min(ceil(wanted) + 1f, room)
        val w = (left + textW + right).coerceIn(minW, maxW)
        val inner = w - left - right
        val t = lay(title, titlePaint, inner, lines, at)
        val s = sub?.let { lay(it, subPaint, inner, 1) }
        val textH = t.height + (s?.let { it.height + 2 * dp } ?: 0f)
        val h = max(if (s != null) 56 * dp else H_DP * dp, textH + 26 * dp)
        val hits = ArrayList<Hit>()
        hits.add(Hit(ID_CONTROL, RectF(w - 50 * dp, 0f, w, min(h, 56 * dp)), controlAction))
        if (bodyAction != null) hits.add(Hit(ID_BODY, RectF(0f, 0f, w, h), bodyAction))
        val color = when {
            kind == Kind.ERROR -> palette.err
            kind == Kind.DONE && glyph == Glyph.BANG -> palette.warn
            kind == Kind.DONE -> palette.ok
            else -> palette.onSurface
        }
        return Scene(kind, state, w, h, min(h / 2f, 28 * dp), h, glyph, color, t, s, sub.orEmpty(), control, null, false, emptyList(), hits, preset, textH)
    }

    /** An expanded pill: a header row, the text in question and two buttons. */
    private fun card(
        kind: Kind, state: UiState, title: String, glyph: Glyph, control: Control, controlAction: UiAction, body: String, well: Boolean,
        no: Pair<String, UiAction>, yes: Pair<String, UiAction>, w: Float, preset: DriftPreset,
    ): Scene {
        val headerH = 52 * dp
        val t = lay(title, askPaint, w - TEXT_X_DP * dp - 56 * dp, 1)
        val pad = 16 * dp
        val wellPad = if (well) 12 * dp else 0f
        val b = lay(body.ifEmpty { "…" }, if (well) monoPaint else bodyPaint, w - 2 * pad - 2 * wellPad, 4)
        val bodyH = b.height + 2 * wellPad
        val buttonsTop = headerH + bodyH + 14 * dp
        val h = buttonsTop + BUTTON_H_DP * dp + 14 * dp
        val half = (w - 2 * pad - 8 * dp) / 2f
        val hits = listOf(
            Hit(ID_CONTROL, RectF(w - 52 * dp, 0f, w, headerH), controlAction),
            Hit(ID_NO, RectF(pad, buttonsTop - 4 * dp, pad + half, h - 6 * dp), no.second),
            Hit(ID_YES, RectF(pad + half + 8 * dp, buttonsTop - 4 * dp, w - pad, h - 6 * dp), yes.second),
        )
        return Scene(
            kind, state, w, h, 28 * dp, headerH, glyph, if (kind == Kind.APPROVAL) palette.warn else palette.onSurface, t, null, "",
            control, b, well, listOf(no.first to false, yes.first to true), hits, preset, t.height.toFloat(),
        )
    }

    // ---------------------------------------------------------------- drawing

    override fun onDraw(canvas: Canvas) {
        val s = scene ?: return
        if (!shown) return
        val now = SystemClock.uptimeMillis()
        val dt = if (lastFrame == 0L) 0.016f else ((now - lastFrame) / 1000f).coerceAtMost(0.05f)
        lastFrame = now
        val reduce = Palette.reduceMotion(context)
        wSpring.step(dt); hSpring.step(dt); corner.step(dt); pop.step(dt); glyphPop.step(dt)

        // Appear and dismiss.
        var scale = 0.72f + 0.28f * pop.value
        var dy = (1f - pop.value.coerceIn(0f, 1f)) * -10f * dp
        if (hiding) {
            val k = ((now - hideAt) / 160f).coerceIn(0f, 1f)
            opacity = min(opacity, 1f - k)
            scale *= 1f - 0.08f * k
            dy -= 6f * dp * k
            if (k >= 1f) {
                shown = false; hiding = false; scene = null; previous = null
                drift.pill.setEmpty(); drift.invalidate()
                onGone?.also { onGone = null }?.invoke()
                return
            }
        } else if (opacity < 1f) {
            opacity = min(1f, opacity + dt / 0.14f)
        }
        var dx = 0f
        if (shakeAt != 0L) {
            val k = (now - shakeAt) / 400f
            if (k >= 1f) shakeAt = 0L else dx = 6f * dp * sin(k * 3f * 2f * PI.toFloat()) * (1f - k)
        }
        val w = wSpring.value * scale
        val h = hSpring.value * scale
        val cx = getWidth() / 2f + dx
        val top = topInset + TOP_GAP_DP * dp + dy
        rect.set(cx - w / 2f, top, cx + w / 2f, top + h)
        val r = min(corner.value * scale, h / 2f)

        // The body.
        paint.style = Paint.Style.FILL
        paint.shader = null
        paint.color = Palette.fade(palette.surface, opacity)
        if (drift.forceFallback || android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU) {
            paint.setShadowLayer(12 * dp, 0f, 4 * dp, Palette.withAlpha(Color.BLACK, (if (palette.dark) 0.28f else 0.16f) * opacity))
        } else {
            paint.clearShadowLayer()
        }
        canvas.drawRoundRect(rect, r, r, paint)
        paint.clearShadowLayer()

        // The smoke: its numbers move every frame, its picture as often as the state needs.
        val d = drift.driver
        d.reduce = reduce
        val heardLong = s.kind == Kind.HEARD && now - s.born > 1200
        d.set(
            when {
                hiding -> DriftPreset.CLOSE
                now - openedAt < 420 -> DriftPreset.OPEN
                heardLong -> DriftPreset.THINK
                else -> s.preset
            },
        )
        d.frame(dt, palette.colors(d.wants()))
        drift.pill.set(rect)
        drift.radius = r
        drift.markX = rect.left + MARK_CX_DP * dp * scale
        drift.markY = rect.top + min(s.headerH * scale, h) / 2f
        drift.pillAlpha = opacity
        // The quiet zone: from the text's left edge to the control, as tall as the text block (cards: the whole body).
        val quietTop = if (s.body != null) rect.top + 6 * dp else rect.top + (h - min(h - 16 * dp, s.textH + 6 * dp)) / 2f
        val quietBottom = if (s.body != null) rect.bottom - 8 * dp else rect.bottom - (h - min(h - 16 * dp, s.textH + 6 * dp)) / 2f
        drift.text.set(rect.left + (TEXT_X_DP - 4) * dp, quietTop, rect.right - (if (s.body != null) 10 else 50) * dp, quietBottom)
        val moving = !wSpring.settled || !hSpring.settled || !pop.settled || previous != null || opacity < 1f || shakeAt != 0L || hiding
        val every = when {
            moving -> 1
            d.calmNow -> 4
            d.preset == DriftPreset.ASK || d.preset == DriftPreset.APPROVE || d.preset == DriftPreset.HEARD -> 2
            else -> 1
        }
        // Redraw as often as the state needs: every frame while something moves or the smoke is lively, a few times
        // a second when it only drifts, and not at all when motion is reduced and nothing changes.
        drift.invalidate()
        val live = s.kind == Kind.WORKING || s.kind == Kind.APPROVAL || s.kind == Kind.LISTENING
        when {
            reduce && !moving && !live -> Unit
            reduce && !moving -> postInvalidateDelayed(250)
            every == 1 -> postInvalidateOnAnimation()
            else -> postInvalidateDelayed(16L * every - 6)
        }
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val s = scene ?: return
        if (!shown || rect.isEmpty) return
        val now = SystemClock.uptimeMillis()
        val r = drift.radius

        // Rim: a hairline all round and a soft highlight along the top.
        stroke.shader = null
        stroke.strokeWidth = dp
        stroke.color = Palette.fade(palette.hairline, opacity)
        tmp.set(rect); tmp.inset(dp / 2f, dp / 2f)
        canvas.drawRoundRect(tmp, r, r, stroke)
        stroke.shader = LinearGradient(
            0f, rect.top, 0f, rect.top + min(rect.height() / 2f, 24 * dp),
            Palette.withAlpha(Color.WHITE, (if (palette.dark) 0.10f else 0.60f) * opacity), Color.TRANSPARENT, Shader.TileMode.CLAMP,
        )
        canvas.drawRoundRect(tmp, r, r, stroke)
        stroke.shader = null

        clip.reset()
        clip.addRoundRect(rect, r, r, Path.Direction.CW)
        canvas.save()
        canvas.clipPath(clip)
        val prev = previous
        val reduce = Palette.reduceMotion(context)
        if (prev != null) {
            val t = (now - swapAt).toFloat()
            val out = 1f - (t / (if (reduce) 150f else 90f)).coerceIn(0f, 1f)
            val into = ((t - (if (reduce) 0f else 60f)) / 160f).coerceIn(0f, 1f)
            if (out > 0f) drawScene(canvas, prev, out * opacity, if (reduce) 0f else -3 * dp * (1f - out), now)
            drawScene(canvas, s, into * opacity, if (reduce) 0f else 4 * dp * (1f - into), now)
            if (into >= 1f) previous = null
        } else {
            drawScene(canvas, s, opacity, 0f, now)
        }
        canvas.restore()
    }

    private fun drawScene(canvas: Canvas, s: Scene, alpha: Float, rise: Float, now: Long) {
        if (alpha <= 0.003f) return
        val left = rect.left
        val right = rect.right
        val top = rect.top + rise
        val rowMid = top + min(s.headerH, max(rect.height(), H_DP * dp * 0.6f)) / 2f
        drawGlyph(canvas, s, left + MARK_CX_DP * dp, rowMid, alpha, now)

        // Text block of the header row.
        val tx = left + TEXT_X_DP * dp
        val title = s.title
        if (title != null) {
            val blockH = title.height + (s.sub?.let { it.height + 2 * dp } ?: 0f)
            val ty = if (s.body != null) top + (s.headerH - title.height) / 2f else top + (s.h - blockH) / 2f
            title.paint.color = Palette.fade(palette.onSurface, alpha)
            canvas.save(); canvas.translate(tx, ty); title.draw(canvas); canvas.restore()
            s.sub?.let { sub ->
                val k = if (s.subBorn == 0L) 1f else ((now - s.subBorn) / 180f).coerceIn(0f, 1f)
                sub.paint.color = Palette.fade(palette.onSurface2, alpha * k)
                canvas.save(); canvas.translate(tx, ty + title.height + 2 * dp + 4 * dp * (1f - k)); sub.draw(canvas); canvas.restore()
            }
        }

        // Control: always the same spot, measured from the right edge.
        val ccx = right - PAD_DP * dp - CONTROL_DP * dp / 2f
        val ccy = top + min(s.headerH, 56 * dp) / 2f
        if (s.kind == Kind.WORKING) {
            val st = s.state as UiState.Working
            val secs = ((SystemClock.uptimeMillis() - st.startedAt) / 1000).coerceAtLeast(0)
            metaPaint.color = Palette.fade(palette.onSurface3, alpha)
            val mx = ccx - CONTROL_DP * dp / 2f - 8 * dp
            val elapsed = "%d:%02d".format(secs / 60, secs % 60)
            if (st.stepsDone > 0) {
                canvas.drawText(elapsed, mx, ccy - 3 * dp, metaPaint)
                canvas.drawText(if (st.stepsDone == 1) "1 step" else "${st.stepsDone} steps", mx, ccy + 13 * dp, metaPaint)
            } else {
                canvas.drawText(elapsed, mx, ccy + 4.5f * dp, metaPaint)
            }
        }
        drawControl(canvas, s.control, ccx, ccy, alpha)

        // Card body and buttons.
        val body = s.body ?: return
        val pad = 16 * dp
        val wellPad = if (s.bodyWell) 12 * dp else 0f
        val by = top + s.headerH
        if (s.bodyWell) {
            paint.color = Palette.fade(palette.fill, alpha)
            tmp.set(left + pad, by, right - pad, by + body.height + 2 * wellPad)
            canvas.drawRoundRect(tmp, 12 * dp, 12 * dp, paint)
        }
        body.paint.color = Palette.fade(palette.onSurface, alpha)
        canvas.save(); canvas.translate(left + pad + wellPad, by + wellPad); body.draw(canvas); canvas.restore()
        val buttonsTop = top + s.h - 14 * dp - BUTTON_H_DP * dp
        val half = (rect.width() - 2 * pad - 8 * dp) / 2f
        s.buttons.forEachIndexed { i, (label, primary) ->
            val bl = left + pad + i * (half + 8 * dp)
            tmp.set(bl, buttonsTop, bl + half, buttonsTop + BUTTON_H_DP * dp)
            val down = pressed == (if (primary) ID_YES else ID_NO)
            paint.color = Palette.fade(
                when {
                    primary && down -> Palette.mix(palette.primary, palette.onPrimary, 0.18f)
                    primary -> palette.primary
                    down -> palette.fillPress
                    else -> palette.fill
                }, alpha,
            )
            canvas.drawRoundRect(tmp, tmp.height() / 2f, tmp.height() / 2f, paint)
            buttonPaint.color = Palette.fade(if (primary) Palette.withAlpha(palette.onPrimary, 1f) else palette.onSurface, alpha)
            canvas.drawText(label, tmp.centerX(), tmp.centerY() - (buttonPaint.ascent() + buttonPaint.descent()) / 2f, buttonPaint)
        }
    }

    private fun drawControl(canvas: Canvas, control: Control, cx: Float, cy: Float, alpha: Float) {
        if (control == Control.NONE) return
        val down = pressed == ID_CONTROL
        val rr = CONTROL_DP * dp / 2f
        paint.style = Paint.Style.FILL
        if (control == Control.STOP) {
            paint.color = Palette.withAlpha(palette.err, (if (down) 0.42f else 0.24f) * alpha)
            canvas.drawCircle(cx, cy, rr, paint)
            paint.color = Palette.fade(palette.err, alpha)
            tmp.set(cx - 6 * dp, cy - 6 * dp, cx + 6 * dp, cy + 6 * dp)
            canvas.drawRoundRect(tmp, 3 * dp, 3 * dp, paint)
        } else {
            paint.color = Palette.fade(if (down) palette.fillPress else palette.fill, alpha)
            canvas.drawCircle(cx, cy, rr, paint)
            stroke.strokeWidth = 1.75f * dp
            stroke.color = Palette.fade(palette.onSurface2, alpha)
            val k = 4.5f * dp
            canvas.drawLine(cx - k, cy - k, cx + k, cy + k, stroke)
            canvas.drawLine(cx - k, cy + k, cx + k, cy - k, stroke)
        }
    }

    /** The mark: a parachute canopy in a 24 x 24 box (design/tokens.md section 7), with a variant per state. */
    private fun drawGlyph(canvas: Canvas, s: Scene, cx: Float, cy: Float, alpha: Float, now: Long) {
        val t = now / 1000f
        if (s.glyph == Glyph.RING) { drawRing(canvas, s, cx, cy, alpha, now); return }
        canvas.save()
        canvas.translate(cx - 12 * dp, cy - 12.6f * dp)
        canvas.scale(dp, dp)
        val still = Palette.reduceMotion(context)
        if (s.glyph == Glyph.WORK && !still) {
            val k = 1f + 0.03f * sin(t * 2.4f)
            canvas.scale(k, k, 12f, 12.5f)
        }
        stroke.strokeWidth = 1.75f
        stroke.color = Palette.fade(palette.onSurface, alpha)
        path.reset()
        path.addArc(4f, 4.5f, 20f, 20.5f, 180f, 180f)
        path.moveTo(4f, 12.5f)
        path.quadTo(6.67f, 10.6f, 9.33f, 12.5f); path.quadTo(12f, 10.6f, 14.67f, 12.5f); path.quadTo(17.33f, 10.6f, 20f, 12.5f)
        canvas.drawPath(path, stroke)
        paint.style = Paint.Style.FILL
        when (s.glyph) {
            Glyph.CHECK -> {
                val k = glyphPop.value
                canvas.scale(k, k, 12f, 17f)
                stroke.strokeWidth = 2.1f
                stroke.color = Palette.fade(s.glyphColor, alpha)
                path.reset(); path.moveTo(7.8f, 16.6f); path.lineTo(10.9f, 19.7f); path.lineTo(16.4f, 14.2f)
                canvas.drawPath(path, stroke)
            }
            Glyph.BANG -> {
                stroke.strokeWidth = 2.1f
                stroke.color = Palette.fade(s.glyphColor, alpha)
                canvas.drawLine(12f, 14.6f, 12f, 18f, stroke)
                paint.color = Palette.fade(s.glyphColor, alpha)
                canvas.drawCircle(12f, 21.2f, 1.25f, paint)
            }
            else -> {
                var px = 12f
                var pr = 1.5f
                if (s.glyph == Glyph.LISTEN) pr = 1.5f + 0.9f * drift.driver.level
                if (s.glyph == Glyph.THINK && !still) px = 12f + 2.6f * sin(t * 2f * PI.toFloat() / 2.4f)
                canvas.drawLine(4f, 12.5f, px, 20.2f, stroke)
                canvas.drawLine(20f, 12.5f, px, 20.2f, stroke)
                stroke.color = Palette.fade(palette.onSurface, alpha * 0.6f)
                canvas.drawLine(12f, 11.6f, px, 20.2f, stroke)
                paint.color = Palette.fade(palette.onSurface, alpha)
                canvas.drawCircle(px, 20.6f, pr, paint)
            }
        }
        canvas.restore()
    }

    /** The approval countdown: a ring that drains clockwise with the seconds left inside. Empty means no. */
    private fun drawRing(canvas: Canvas, s: Scene, cx: Float, cy: Float, alpha: Float, now: Long) {
        val st = s.state as UiState.Approval
        val total = max(st.deadlineAt - approvalShownAt, 1L).toFloat()
        val left = (st.deadlineAt - now).coerceAtLeast(0L)
        val rr = 12 * dp
        stroke.strokeWidth = 2.6f * dp
        stroke.color = Palette.fade(palette.hairline, alpha)
        canvas.drawCircle(cx, cy, rr, stroke)
        stroke.color = Palette.fade(palette.warn, alpha)
        tmp.set(cx - rr, cy - rr, cx + rr, cy + rr)
        canvas.drawArc(tmp, -90f, -360f * (left / total).coerceIn(0f, 1f), false, stroke)
        ringPaint.textSize = 11.5f * sp
        ringPaint.color = Palette.fade(palette.onSurface, alpha)
        canvas.drawText(ceil(left / 1000f).toInt().toString(), cx, cy - (ringPaint.ascent() + ringPaint.descent()) / 2f, ringPaint)
    }

    companion object {
        const val H_DP = 48f
        const val TOP_GAP_DP = 8f
        const val PAD_DP = 6f
        const val CONTROL_DP = 36f
        const val MARK_CX_DP = 24f
        const val TEXT_X_DP = 52f
        const val META_W_DP = 50f
        const val BUTTON_H_DP = 44f
        const val ID_BODY = 0
        const val ID_CONTROL = 1
        const val ID_NO = 2
        const val ID_YES = 3
        private val MEDIUM: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        private val REGULAR: Typeface = Typeface.create("sans-serif", Typeface.NORMAL)
    }
}
