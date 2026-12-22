package dev.parachute.android.app

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.view.View
import android.widget.Checkable
import dev.parachute.android.R

/**
 * A Material 3 switch drawn by hand (the platform Switch cannot be given this shape without AndroidX):
 * a 52×32 pill track; off, a small grey thumb on an outlined track; on, a large thumb on the primary colour.
 */
class Toggle(context: Context) : View(context), Checkable {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val d = resources.displayMetrics.density
    private val primary = context.getColor(R.color.primary)
    private val onPrimary = context.getColor(R.color.on_primary)
    private val track = context.getColor(R.color.surface_high)
    private val outline = context.getColor(R.color.on_surface_variant)
    private var checked = false
    private var t = 0f
    private var animator: ValueAnimator? = null

    /** Called when the user (not [setChecked]) changes the switch. */
    var onChange: (Boolean) -> Unit = {}

    init {
        isClickable = true
        isFocusable = true
        setOnClickListener { toggle(); onChange(checked) }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) = setMeasuredDimension((52 * d).toInt(), (32 * d).toInt())

    override fun isChecked() = checked
    override fun toggle() = setChecked(!checked, animate = true)
    override fun setChecked(value: Boolean) = setChecked(value, animate = false)

    private fun setChecked(value: Boolean, animate: Boolean) {
        checked = value
        animator?.cancel()
        val end = if (value) 1f else 0f
        if (!animate || !isLaidOut || Kit.reduceMotion(context)) { t = end; invalidate(); return }
        animator = ValueAnimator.ofFloat(t, end).apply {
            duration = 180
            addUpdateListener { t = it.animatedValue as Float; invalidate() }
            start()
        }
        contentDescription = if (value) "On" else "Off"
    }

    private fun mix(a: Int, b: Int, f: Float): Int {
        fun ch(shift: Int) = ((a shr shift and 0xFF) + ((b shr shift and 0xFF) - (a shr shift and 0xFF)) * f).toInt() and 0xFF
        return (ch(24) shl 24) or (ch(16) shl 16) or (ch(8) shl 8) or ch(0)
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val h = height.toFloat()
        paint.style = Paint.Style.FILL
        paint.color = mix(track, primary, t)
        canvas.drawRoundRect(0f, 0f, w, h, h / 2, h / 2, paint)
        if (t < 1f) {
            paint.style = Paint.Style.STROKE
            paint.strokeWidth = 2 * d
            paint.color = Kit.alpha(outline, 0.7f * (1 - t))
            canvas.drawRoundRect(d, d, w - d, h - d, h / 2, h / 2, paint)
            paint.style = Paint.Style.FILL
        }
        val radius = (8 + 4 * t) * d
        val cx = h / 2 + (w - h) * t
        paint.color = mix(outline, onPrimary, t)
        canvas.drawCircle(cx, h / 2, radius, paint)
    }
}
