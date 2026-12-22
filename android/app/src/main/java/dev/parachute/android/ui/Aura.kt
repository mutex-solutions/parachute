package dev.parachute.android.ui

import android.annotation.SuppressLint
import android.annotation.TargetApi
import android.content.Context
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RuntimeShader
import android.graphics.SweepGradient
import android.os.Build
import android.os.SystemClock
import android.view.RoundedCorner
import android.view.View
import android.view.ViewGroup
import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.pow
import kotlin.math.sin

/**
 * Aura: the glow that runs round the whole screen while Parachute is in charge of the phone (design/tokens.md
 * section 5). It follows the display's rounded corners, sweeps in from the pill, travels slowly round the screen
 * and breathes out when the work ends; while a step waits for approval it turns amber and slow.
 *
 * It is drawn in four thin strips along the screen edges, each its own small window that never takes touches
 * ([Overlay] adds and removes them through [host]). The middle of the screen has no Parachute window over it at
 * all, so apps there are composited exactly as without Parachute. Each strip is a quarter of the screen's
 * resolution, kept in a hardware layer and scaled up; a glow has no sharp edges to lose.
 */
internal class Aura(private val context: Context, private val host: Host) {
    /** How [Overlay] puts a strip on screen: [bounds] are in screen pixels. */
    interface Host {
        fun addStrip(view: View, bounds: Rect): Boolean
        fun removeStrip(view: View)
    }

    /** WORK travels round the screen; HOLD (waiting for the user) settles: narrower, fainter, no travel. */
    enum class Mode(val lap: Float, val breathBase: Float, val breathAmp: Float, val breathPeriod: Float, val reach: Float, val alpha: Float) {
        WORK(24f, 0.95f, 0.05f, 5.0f, 1.0f, 1.0f),
        HOLD(1e9f, 0.92f, 0.08f, 3.2f, 0.62f, 0.64f),
    }

    /** Debug builds: draw the Android 11/12 version on any phone. */
    var forceFallback = false
    private var palette = Palette(context)
    private val density = context.resources.displayMetrics.density
    private val strips = ArrayList<Strip>()
    private var screenW = 0; private var screenH = 0
    private var cornerDp = 0f

    private var mode = Mode.WORK
    private var on = false
    private var tOn = 0f; private var tOff = 0f
    private var fade = 0f; private var fadeAtOff = 0f
    private var exhale = false; private var fast = false
    private var ph = (Math.random() * 30).toFloat(); private var lapph = 0f; private var brph = 0f
    private val pal = FloatArray(12)
    private var palReady = false
    private var lastFrame = 0L
    private var breath = 1f; private var g = 1.4f; private var boost = 1f; private var alpha = 1f
    private var modeReach = 1f; private var modeAlpha = 1f

    val showing: Boolean get() = on || fade > 0.002f

    fun show(m: Mode) {
        mode = m
        if (!on) { on = true; tOn = 0f; lastFrame = 0L }
        if (strips.isEmpty()) build()
        strips.forEach { it.redraw() }
    }

    /** Fades out: with a short breath out when the work ended by itself, quickly when the user pressed Stop. */
    fun hide(quick: Boolean = false) {
        if (!on) return
        on = false; tOff = 0f; fadeAtOff = fade; exhale = !quick; fast = quick
        strips.forEach { it.redraw() }
    }

    /** Hides or shows the strips at once (for a screenshot taken for the agent). */
    fun setAlpha(a: Float) = strips.forEach { it.alpha = a }

    /** Takes the strips off the screen at once. */
    fun remove() {
        strips.forEach { host.removeStrip(it) }
        strips.clear()
        on = false; fade = 0f
    }

    /** Dark/light, a new wallpaper palette or a rotated screen. */
    fun reconfigure() {
        palette = Palette(context)
        val was = on
        val m = mode
        if (strips.isNotEmpty()) { strips.forEach { host.removeStrip(it) }; strips.clear() }
        if (was) { build(); show(m) }
    }

    private fun build() {
        val wm = context.getSystemService(Context.WINDOW_SERVICE) as android.view.WindowManager
        val b = wm.currentWindowMetrics.bounds
        screenW = b.width(); screenH = b.height()
        cornerDp = displayCornerRadius() / density
        val t = ceil(REACH_DP * 1.6f * 1.15f * density).toInt()
        for (r in listOf(Rect(0, 0, screenW, t), Rect(0, screenH - t, screenW, screenH), Rect(0, t, t, screenH - t), Rect(screenW - t, t, screenW, screenH - t))) {
            val s = Strip(context, r)
            if (host.addStrip(s, r)) strips.add(s)
        }
    }

    /** The radius of the screen's corners in pixels; 0 on square screens and before Android 12. */
    private fun displayCornerRadius(): Float {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return 0f
        val d = runCatching { context.display }.getOrNull() ?: return 0f
        return listOf(
            RoundedCorner.POSITION_TOP_LEFT, RoundedCorner.POSITION_TOP_RIGHT,
            RoundedCorner.POSITION_BOTTOM_LEFT, RoundedCorner.POSITION_BOTTOM_RIGHT,
        ).maxOf { d.getRoundedCorner(it)?.radius ?: 0 }.toFloat()
    }

    private fun easeOutCubic(t: Float) = 1f - (1f - t.coerceIn(0f, 1f)).pow(3)

    /** Moves the glow's clock on. The four strips all call it; only the first call of a frame does the work. */
    private fun advance(now: Long) {
        if (now - lastFrame in 0..3) return
        val dt = if (lastFrame == 0L) 0.016f else ((now - lastFrame) / 1000f).coerceIn(0f, 0.05f)
        lastFrame = now
        val reduce = Palette.reduceMotion(context)
        g = 1.4f; boost = 1f
        if (on) {
            tOn += dt
            fade = maxOf(fade, easeOutCubic(tOn / 0.52f))
            if (!reduce) g = 1.18f * easeOutCubic(tOn / 0.70f) + if (tOn > 0.70f) 0.2f else 0f
        } else {
            tOff += dt
            val ex = if (exhale && !fast && !reduce) 0.18f else 0f
            if (tOff < ex) {
                boost = 1f + 0.35f * sin(PI.toFloat() * tOff / ex)
            } else {
                val k = ((tOff - ex) / (if (fast) 0.22f else 0.60f)).coerceIn(0f, 1f)
                fade = fadeAtOff * (1f - k * k)
            }
        }
        if (!reduce) { ph += dt; lapph += dt / mode.lap; brph += dt / mode.breathPeriod }
        breath = if (reduce) 1f else mode.breathBase + mode.breathAmp * sin(2f * PI.toFloat() * brph)
        val colors = colors()
        val want = FloatArray(12)
        for (i in 0 until 4) Smoke.linear(colors[i], want, i * 3)
        if (!palReady) { want.copyInto(pal); palReady = true }
        for (i in 0 until 12) pal[i] = Smoke.follow(pal[i], want[i], dt, 0.16f)
        modeReach = Smoke.follow(modeReach, mode.reach, dt, 0.25f)
        modeAlpha = Smoke.follow(modeAlpha, mode.alpha, dt, 0.25f)
        alpha = (if (palette.dark) 0.76f else 0.78f) * modeAlpha * minOf(1.15f, boost)
        if (!showing && strips.isNotEmpty()) strips[0].post { if (!showing) remove() }
    }

    private fun colors() = if (mode == Mode.HOLD) palette.warnSmoke else palette.glow

    /**
     * One edge of the screen: the root view of that strip's window. [bounds] is where it sits, in screen pixels.
     * The drawing happens in a child a quarter as large in each direction, which the compositor scales up.
     */
    @SuppressLint("ViewConstructor")
    private inner class Strip(context: Context, private val bounds: Rect) : ViewGroup(context) {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
        private var shader: Any? = null
        private var sweep: SweepGradient? = null
        private val sweepMatrix = Matrix()
        private val outline = Path()
        private val small = object : View(context) {
            override fun onDraw(canvas: Canvas) {
                advance(SystemClock.uptimeMillis())
                if (!showing) return
                // A window can be given a software canvas (seen right after a dark/light switch); shaders need the GPU.
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !forceFallback && canvas.isHardwareAccelerated) drawShader(canvas)
                else { if (!canvas.isHardwareAccelerated) android.util.Log.w("ParachuteUi", "software canvas (glow)"); drawFallback(canvas) }
                // The motion is slow: every second frame is plenty, except during the sweep in and the fade out.
                if (Palette.reduceMotion(context) && on && tOn > 0.6f) return
                if (!on || tOn < 0.9f) postInvalidateOnAnimation() else postInvalidateDelayed(30)
            }
        }

        init {
            importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
            small.setLayerType(LAYER_TYPE_HARDWARE, null)
            small.pivotX = 0f; small.pivotY = 0f
            small.scaleX = SCALE.toFloat(); small.scaleY = SCALE.toFloat()
            addView(small)
            val r = cornerDp * density / SCALE
            outline.addRoundRect(0f, 0f, screenW / SCALE.toFloat(), screenH / SCALE.toFloat(), r, r, Path.Direction.CW)
            outline.offset(-bounds.left / SCALE.toFloat(), -bounds.top / SCALE.toFloat())
        }

        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) = setMeasuredDimension(bounds.width(), bounds.height())

        override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) =
            small.layout(0, 0, ceil(bounds.width() / SCALE.toFloat()).toInt(), ceil(bounds.height() / SCALE.toFloat()).toInt())

        fun redraw() = small.invalidate()

        @TargetApi(Build.VERSION_CODES.TIRAMISU)
        private fun drawShader(canvas: Canvas) {
            val s = (shader as? RuntimeShader) ?: RuntimeShader(Smoke.AURA).also { shader = it }
            s.setFloatUniform("u_dpr", density / SCALE)
            s.setFloatUniform("u_origin", bounds.left / density, bounds.top / density)
            s.setFloatUniform("u_size", screenW / density, screenH / density)
            s.setFloatUniform("u_R", cornerDp)
            s.setFloatUniform("u_T", REACH_DP * modeReach)
            s.setFloatUniform("u_ph", ph)
            s.setFloatUniform("u_lapph", lapph)
            s.setFloatUniform("u_breath", breath)
            s.setFloatUniform("u_fade", fade)
            s.setFloatUniform("u_g", g)
            s.setFloatUniform("u_alpha", alpha)
            s.setFloatUniform("u_boost", boost)
            s.setFloatUniform("u_sat", if (palette.dark) 1f else 1.24f)
            s.setFloatUniform("u_poolMin", if (palette.dark) 0.50f else 0.50f)
            s.setFloatUniform("u_wide", if (palette.dark) 0.15f else 0.10f)
            s.setFloatUniform("u_p0", pal[0], pal[1], pal[2])
            s.setFloatUniform("u_p1", pal[3], pal[4], pal[5])
            s.setFloatUniform("u_p2", pal[6], pal[7], pal[8])
            s.setFloatUniform("u_p3", pal[9], pal[10], pal[11])
            paint.shader = s
            paint.style = Paint.Style.FILL
            canvas.drawPaint(paint)
        }

        /**
         * Android 11 and 12 (no runtime shaders): the four colours as a wheel that turns round the screen, stroked
         * several times along the screen outline, each stroke wider and fainter. Drawn small and scaled up, the
         * strokes melt into one soft glow.
         */
        private fun drawFallback(canvas: Canvas) {
            val c = colors()
            val cx = (screenW / 2f - bounds.left) / SCALE; val cy = (screenH / 2f - bounds.top) / SCALE
            val sw = sweep ?: SweepGradient(cx, cy, intArrayOf(c[0], c[1], c[2], c[3], c[0], c[1], c[2], c[3], c[0]), null).also { sweep = it }
            sweepMatrix.setRotate((lapph * 360f) % 360f, cx, cy)
            sw.setLocalMatrix(sweepMatrix)
            paint.shader = sw
            paint.style = Paint.Style.STROKE
            val k = density / SCALE
            for (i in 0 until LAYERS) {
                val f = i / (LAYERS - 1f)
                paint.strokeWidth = (2.5f + f * f * REACH_DP * modeReach * 1.5f) * k
                paint.alpha = (255 * fade * alpha * breath * (0.55f * (1f - f) * (1f - f) + 0.04f)).toInt().coerceIn(0, 255)
                canvas.drawPath(outline, paint)
            }
        }
    }

    private companion object {
        const val SCALE = 4
        const val REACH_DP = 30f
        const val LAYERS = 9
    }
}
