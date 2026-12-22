package dev.parachute.android.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.os.SystemClock
import android.view.View

/**
 * Shows where the agent acts: the target's outline lights up and a ring opens from its middle, like a canopy
 * opening. Each mark lives [LIFE_MS]. A white under-stroke keeps it readable on any background.
 *
 * The view sits in a small window of its own that [Overlay] puts round the live marks and removes when the last
 * one has faded ([onIdle]); marks are given in screen pixels and [originX], [originY] say where the window is.
 */
internal class TapMarkView(context: Context) : View(context) {
    var originX = 0; var originY = 0
    var onIdle: (() -> Unit)? = null

    /** How far a mark draws beyond its target, in pixels. */
    val reach: Int get() = (64 * dp).toInt()

    /** The targets of the marks that are still showing. */
    fun live(): List<RectF> = marks.map { it.rect }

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
        if (marks.isEmpty()) { onIdle?.invoke(); return }
        canvas.translate(-originX.toFloat(), -originY.toFloat())
        val still = Palette.reduceMotion(context)
        for (m in marks) {
            val p = ((now - m.at) / LIFE_MS.toFloat()).coerceIn(0f, 1f)
            val out = 1f - (1f - p) * (1f - p) * (1f - p)
            val fade = (1f - p) * (1f - p)
            val cx = m.rect.centerX(); val cy = m.rect.centerY()
            val c1 = palette.smoke[0]; val c2 = palette.smoke[1]

            // The target's outline: pops slightly outwards and fades.
            val grow = (if (still) 4f else 3f + 7f * out) * dp
            box.set(m.rect); box.inset(-grow, -grow)
            val r = minOf(minOf(box.width(), box.height()) / 2f, 18 * dp)
            paint.style = Paint.Style.FILL
            paint.color = Palette.withAlpha(c1, 0.16f * fade)
            canvas.drawRoundRect(box, r, r, paint)
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 4.5f * dp
            paint.color = Palette.withAlpha(0xFFFFFFFF.toInt(), 0.75f * fade)
            canvas.drawRoundRect(box, r, r, paint)
            paint.strokeWidth = 2.5f * dp
            paint.color = Palette.withAlpha(c1, fade)
            canvas.drawRoundRect(box, r, r, paint)

            if (still) continue
            // The ring from the touch point, and the touch point itself.
            val ring = (10f + 46f * out) * dp
            paint.strokeWidth = (5f - 3f * out) * dp
            paint.color = Palette.withAlpha(0xFFFFFFFF.toInt(), 0.6f * fade)
            canvas.drawCircle(cx, cy, ring, paint)
            paint.strokeWidth = (3f - 1.5f * out) * dp
            paint.color = Palette.withAlpha(c2, 0.95f * fade)
            canvas.drawCircle(cx, cy, ring, paint)
            paint.style = Paint.Style.FILL
            paint.color = Palette.withAlpha(0xFFFFFFFF.toInt(), 0.9f * fade)
            canvas.drawCircle(cx, cy, 7f * dp * (1f - 0.4f * out), paint)
            paint.color = Palette.withAlpha(c1, fade)
            canvas.drawCircle(cx, cy, 5f * dp * (1f - 0.4f * out), paint)
        }
        postInvalidateOnAnimation()
    }

    private companion object {
        const val LIFE_MS = 750L
        const val MAX = 6
    }
}
