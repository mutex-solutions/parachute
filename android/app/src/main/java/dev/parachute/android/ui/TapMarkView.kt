package dev.parachute.android.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.os.SystemClock
import android.view.View

/**
 * Shows where the agent acts (design/spec.md section 4): a dot lands on the spot, two rings open from it like a
 * canopy seen from above, and the target gets an outline. An under-stroke in the body colour keeps it readable
 * on any background. Each mark lives [LIFE_MS].
 *
 * The view sits in a small window of its own that [Overlay] puts round the live marks and removes when the last
 * one has faded ([onIdle]); marks are given in screen pixels and [originX], [originY] say where the window is.
 */
internal class TapMarkView(context: Context) : View(context) {
    var originX = 0; var originY = 0
    var onIdle: (() -> Unit)? = null

    /** How far a mark draws beyond its target, in pixels. */
    val reach: Int get() = (40 * dp).toInt()

    /** The targets of the marks that are still showing, and the held outline if there is one. */
    fun live(): List<RectF> = marks.map { it.rect } + listOfNotNull(held)

    /** The control a question is about: outlined in the warning colour until [release]. */
    private var held: RectF? = null
    private var heldAt = 0L
    private var releasedAt = 0L

    fun hold(left: Int, top: Int, right: Int, bottom: Int) {
        held = RectF(left.toFloat(), top.toFloat(), right.toFloat(), bottom.toFloat())
        heldAt = SystemClock.uptimeMillis(); releasedAt = 0L
        invalidate()
    }

    fun release() { if (held != null && releasedAt == 0L) { releasedAt = SystemClock.uptimeMillis(); invalidate() } }

    val holding: Boolean get() = held != null && releasedAt == 0L

    private class Mark(val rect: RectF, val at: Long)

    private var palette = Palette(context)
    private val dp = resources.displayMetrics.density
    private val marks = ArrayList<Mark>()
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val box = RectF()

    fun reloadPalette() { palette = Palette(context) }

    fun mark(left: Int, top: Int, right: Int, bottom: Int) {
        if (marks.size >= MAX) marks.removeAt(0)
        marks.add(Mark(RectF(left.toFloat(), top.toFloat(), right.toFloat(), bottom.toFloat()), SystemClock.uptimeMillis()))
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        val now = SystemClock.uptimeMillis()
        marks.removeAll { now - it.at > LIFE_MS }
        if (held != null && releasedAt != 0L && now - releasedAt > 180) held = null
        if (marks.isEmpty() && held == null) { onIdle?.invoke(); return }
        canvas.translate(-originX.toFloat(), -originY.toFloat())
        held?.let { h ->
            // The outline of the control in question: amber, 2 dp, breathing slowly so the eye finds it.
            val a = ((now - heldAt) / 180f).coerceIn(0f, 1f) * (if (releasedAt == 0L) 1f else (1f - (now - releasedAt) / 180f).coerceIn(0f, 1f))
            val breath = if (Palette.reduceMotion(context)) 1f else 0.78f + 0.22f * kotlin.math.sin((now - heldAt) / 1000f * 3.6f).let { it * it }
            box.set(h); box.inset(-6 * dp, -6 * dp)
            val r = minOf(minOf(box.width(), box.height()) / 2f, 12 * dp)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 10f * dp
            paint.color = Palette.withAlpha(palette.warn, 0.16f * a * breath)
            canvas.drawRoundRect(box, r, r, paint)
            paint.strokeWidth = 5f * dp
            paint.color = Palette.withAlpha(Palette.withAlpha(palette.surface, 1f), 0.85f * a)
            canvas.drawRoundRect(box, r, r, paint)
            paint.strokeWidth = 2f * dp
            paint.color = Palette.withAlpha(palette.warn, a * breath)
            canvas.drawRoundRect(box, r, r, paint)
        }
        val still = Palette.reduceMotion(context)
        val ink = palette.smoke[0]
        val edge = Palette.withAlpha(palette.surface, 1f)
        for (m in marks) {
            val age = (now - m.at).toFloat()
            val cx = m.rect.centerX(); val cy = m.rect.centerY()

            // The target's outline: in from slightly smaller, holds, out by the end.
            val into = (age / 120f).coerceIn(0f, 1f)
            val out = ((LIFE_MS - age) / 200f).coerceIn(0f, 1f)
            val oa = into * out
            box.set(m.rect); box.inset(-6 * dp, -6 * dp)
            if (!still) { val k = 0.96f + 0.04f * into; box.inset(box.width() * (1f - k) / 2f, box.height() * (1f - k) / 2f) }
            val r = minOf(minOf(box.width(), box.height()) / 2f, 10 * dp)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 5f * dp
            paint.color = Palette.withAlpha(edge, 0.85f * oa)
            canvas.drawRoundRect(box, r, r, paint)
            paint.strokeWidth = 2f * dp
            paint.color = Palette.withAlpha(ink, oa)
            canvas.drawRoundRect(box, r, r, paint)

            // Two landing rings, the second a moment after the first.
            if (!still) for (i in 0..1) {
                val p = ((age - i * RING_GAP_MS) / RING_MS).coerceIn(0f, 1f)
                if (p <= 0f || p >= 1f) continue
                val e = 1f - (1f - p) * (1f - p) * (1f - p)
                val rr = RING_R_DP * dp * (0.3f + 0.7f * e)
                val fade = (1f - p) * (1f - p * 0.4f)
                paint.strokeWidth = 12f * dp
                paint.color = Palette.withAlpha(ink, 0.16f * fade)
                canvas.drawCircle(cx, cy, rr, paint)
                paint.strokeWidth = 5f * dp
                paint.color = Palette.withAlpha(edge, 0.85f * fade)
                canvas.drawCircle(cx, cy, rr, paint)
                paint.strokeWidth = 2f * dp
                paint.color = Palette.withAlpha(ink, fade)
                canvas.drawCircle(cx, cy, rr, paint)
            }

            // The dot: presses in before the real input and stays until the rings have gone.
            val press = if (still) 1f else (age / 80f).coerceIn(0f, 1f)
            val gone = ((DOT_MS - age) / 150f).coerceIn(0f, 1f)
            paint.style = Paint.Style.FILL
            paint.color = Palette.withAlpha(edge, gone)
            canvas.drawCircle(cx, cy, 7f * dp * (1.5f - 0.5f * press), paint)
            paint.color = Palette.withAlpha(ink, gone)
            canvas.drawCircle(cx, cy, 5f * dp * (1.5f - 0.5f * press), paint)
        }
        postInvalidateOnAnimation()
    }

    private companion object {
        const val LIFE_MS = 650L
        const val DOT_MS = 600f
        const val RING_MS = 550f
        const val RING_GAP_MS = 90f
        const val RING_R_DP = 22f
        const val MAX = 6
    }
}
