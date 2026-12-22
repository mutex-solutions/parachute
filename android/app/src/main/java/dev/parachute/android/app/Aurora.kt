package dev.parachute.android.app

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RadialGradient
import android.graphics.Shader
import android.os.SystemClock
import android.view.View
import dev.parachute.android.R
import kotlin.math.sin

/**
 * The app's still-life of Drift, the smoky gradient of the pill (LAB/design/tokens.md §4): four soft clouds, one per
 * smoke colour, wandering on Lissajous paths (the spec's tier C, "blobs", §4.8). It is the backdrop of the home
 * hero and the welcome steps. [level] (0..1, the microphone) makes it swell; with reduced motion it stands still.
 * Redraws at about 30 frames a second and only while attached and visible.
 */
class Aurora(context: Context) : View(context) {
    private val colors = intArrayOf(
        context.getColor(R.color.smoke_a), context.getColor(R.color.smoke_b),
        context.getColor(R.color.smoke_c), context.getColor(R.color.smoke_d),
    )
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val still = Kit.reduceMotion(context)
    private var phase = 7.0
    private var last = 0L
    private var shown = 0f

    /** How alive the smoke is: 0 calm, 1 surging. Follows the value smoothly. */
    var level = 0f

    /** Overall strength, 0..1. */
    var intensity = 0.8f
        set(v) { field = v; invalidate() }

    /** Speed of the drift; the working state flows faster. */
    var speed = 0.25f

    private val wx = floatArrayOf(0.31f, 0.23f, 0.41f, 0.17f)
    private val wy = floatArrayOf(0.37f, 0.29f, 0.19f, 0.43f)
    private val ax = floatArrayOf(0.0f, 1.9f, 3.7f, 5.1f)
    private val ay = floatArrayOf(1.1f, 4.2f, 0.4f, 2.6f)

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0 || h <= 0) return
        val now = SystemClock.uptimeMillis()
        val dt = if (last == 0L) 0f else ((now - last).coerceAtMost(100)) / 1000f
        last = now
        shown += (level - shown) * (1 - Math.exp(-dt / 0.15).toFloat())
        if (!still) phase += dt * (speed + 1.8f * shown) * 2.2
        val radius = maxOf(w, h) * (0.55f + 0.18f * shown)
        for (i in 0..3) {
            val cx = w * (0.5f + 0.42f * sin(phase * wx[i] + ax[i]).toFloat())
            val cy = h * (0.5f + 0.38f * sin(phase * wy[i] + ay[i]).toFloat())
            val a = (intensity * (0.55f + 0.35f * shown)).coerceIn(0f, 1f)
            paint.shader = RadialGradient(
                cx, cy, radius,
                intArrayOf(Kit.alpha(colors[i], a), Kit.alpha(colors[i], a * 0.45f), Kit.alpha(colors[i], 0f)),
                floatArrayOf(0f, 0.45f, 1f), Shader.TileMode.CLAMP,
            )
            canvas.drawRect(0f, 0f, w, h, paint)
        }
        if (!still && isShown) postInvalidateDelayed(33)
    }

    override fun onVisibilityAggregated(isVisible: Boolean) {
        super.onVisibilityAggregated(isVisible)
        last = 0
        if (isVisible) invalidate()
    }
}
