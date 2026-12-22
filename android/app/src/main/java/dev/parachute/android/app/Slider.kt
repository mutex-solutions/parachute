package dev.parachute.android.app

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.widget.SeekBar
import dev.parachute.android.R

/**
 * The Material 3 slider: a 16 dp track in two parts with a gap around a thin upright handle. Only the drawing is
 * ours; touch, keys and TalkBack are the platform's [SeekBar].
 */
class Slider(context: Context) : SeekBar(context) {
    private val d = resources.displayMetrics.density
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val on = context.getColor(R.color.primary)
    // A tint of the same colour: the container roles come too close to it on some wallpapers.
    private val off = Kit.alpha(on, 0.42f)

    init {
        background = null
        thumb = null
        progressDrawable = null
        splitTrack = false
        setPadding((8 * d).toInt(), 0, (8 * d).toInt(), 0)
    }

    override fun drawableStateChanged() { super.drawableStateChanged(); invalidate() }

    override fun onDraw(canvas: Canvas) {
        val left = paddingLeft.toFloat()
        val right = (width - paddingRight).toFloat()
        val share = if (max > 0) progress.toFloat() / max else 0f
        val x = if (layoutDirection == LAYOUT_DIRECTION_RTL) right - (right - left) * share else left + (right - left) * share
        val cy = height / 2f
        val gap = 8 * d
        val (before, after) = if (layoutDirection == LAYOUT_DIRECTION_RTL) off to on else on to off
        track(canvas, left - 6 * d, x - gap, cy, before)
        track(canvas, x + gap, right + 6 * d, cy, after)
        // The handle is thinner while it is held, as in Material 3.
        val half = (if (isPressed) 1f else 2f) * d
        paint.color = on
        canvas.drawRoundRect(x - half, cy - 18 * d, x + half, cy + 18 * d, half, half, paint)
    }

    private fun track(canvas: Canvas, from: Float, to: Float, cy: Float, color: Int) {
        if (to - from < 2 * d) return
        paint.color = color
        val r = minOf(8 * d, (to - from) / 2)
        canvas.drawRoundRect(from, cy - 8 * d, to, cy + 8 * d, r, r, paint)
    }
}
