package dev.parachute.android.ui

import android.annotation.TargetApi
import android.content.Context
import android.graphics.Canvas
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RuntimeShader
import android.graphics.SweepGradient
import android.os.Build
import android.os.SystemClock
import android.view.RoundedCorner
import android.view.View
import kotlin.math.PI
import kotlin.math.ceil
import kotlin.math.pow
import kotlin.math.sin

/**
 * Aura: the glow that runs round the whole screen while Parachute is in charge of the phone (design/tokens.md
 * section 5). It follows the display's rounded corners, sweeps in from the pill, travels slowly round the screen
 * and breathes out when the work ends; while a step waits for approval it turns amber and slow.
 *
 * The view is a quarter of the screen's resolution in each direction, kept in a hardware layer and scaled up by the
 * compositor, and only the band at the edge is drawn, so the glow costs almost nothing. It is never touchable: it
 * lives in the stage window, which passes every touch on.
 */
class EdgeGlowView(context: Context) : View(context) {
    enum class Mode(val lap: Float, val breathBase: Float, val breathAmp: Float, val breathPeriod: Float) {
        WORK(22f, 0.92f, 0.08f, 5.0f),
        HOLD(60f, 0.72f, 0.28f, 2.6f),
    }

    /** Debug builds: draw the Android 11/12 version on any phone. */
    var forceFallback = false
    private var palette = Palette(context)
    private val density = resources.displayMetrics.density
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val band = Path()
    private val outline = Path()
    private var shader: Any? = null
    private var sweep: SweepGradient? = null
    private val sweepMatrix = Matrix()
    private var cornerRadiusDp = 0f
    private var fullW = 0; private var fullH = 0

    private var mode = Mode.WORK
    private var on = false
    private var tOn = 0f; private var tOff = 0f
    private var fade = 0f; private var fadeAtOff = 0f
    private var exhale = false; private var fast = false
    private var ph = (Math.random() * 30).toFloat(); private var lapph = 0f; private var brph = 0f
    private val pal = FloatArray(12)
    private var palReady = false
    private var lastFrame = 0L

    init {
        setLayerType(LAYER_TYPE_HARDWARE, null)
        pivotX = 0f; pivotY = 0f
        scaleX = SCALE.toFloat(); scaleY = SCALE.toFloat()
    }

    val showing: Boolean get() = on || fade > 0.002f

    /** Lays the view out for a stage of [w] x [h] pixels. */
    fun place(w: Int, h: Int) {
        fullW = w; fullH = h
        layout(0, 0, ceil(w / SCALE.toFloat()).toInt(), ceil(h / SCALE.toFloat()).toInt())
        cornerRadiusDp = displayCornerRadius() / density
        val k = density / SCALE
        val reach = REACH_DP * 1.35f * k
        val r = cornerRadiusDp * k
        band.reset()
        band.fillType = Path.FillType.EVEN_ODD
        band.addRect(0f, 0f, w / SCALE.toFloat(), h / SCALE.toFloat(), Path.Direction.CW)
        val inner = maxOf(r - reach, 0f)
        band.addRoundRect(reach, reach, w / SCALE.toFloat() - reach, h / SCALE.toFloat() - reach, inner, inner, Path.Direction.CW)
        outline.reset()
        outline.addRoundRect(0f, 0f, w / SCALE.toFloat(), h / SCALE.toFloat(), r, r, Path.Direction.CW)
        sweep = null
    }

    fun show(m: Mode) {
        mode = m
        if (!on) { on = true; tOn = 0f; lastFrame = 0L }
        invalidate()
    }

    /** Fades out: with a short breath out when the work ended by itself, quickly when the user pressed Stop. */
    fun hide(quick: Boolean = false) {
        if (!on) return
        on = false; tOff = 0f; fadeAtOff = fade; exhale = !quick; fast = quick
        invalidate()
    }

    fun reloadPalette() { palette = Palette(context); sweep = null; invalidate() }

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

    override fun onDraw(canvas: Canvas) {
        val now = SystemClock.uptimeMillis()
        val dt = if (lastFrame == 0L) 0.016f else ((now - lastFrame) / 1000f).coerceAtMost(0.05f)
        lastFrame = now
        val reduce = Palette.reduceMotion(context)
        var g = 1.4f
        var boost = 1f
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
        if (!showing) { lastFrame = 0L; return }
        if (!reduce) { ph += dt; lapph += dt / mode.lap; brph += dt / mode.breathPeriod }
        val breath = if (reduce) 1f else mode.breathBase + mode.breathAmp * sin(2f * PI.toFloat() * brph)
        val colors = if (mode == Mode.HOLD) palette.warnSmoke else palette.smoke
        val want = FloatArray(12)
        for (i in 0 until 4) Smoke.linear(colors[i], want, i * 3)
        if (!palReady) { want.copyInto(pal); palReady = true }
        for (i in 0 until 12) pal[i] = Smoke.follow(pal[i], want[i], dt, 0.16f)
        val alpha = (if (palette.dark) 0.85f else 1f) * minOf(1.15f, boost)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !forceFallback) drawShader(canvas, breath, g, alpha, boost)
        else drawFallback(canvas, colors, breath, alpha)
        // The motion is slow: every second frame is plenty, except during the sweep in and the fade out.
        if (reduce && on && tOn > 0.6f) return
        if (!on || tOn < 0.9f) postInvalidateOnAnimation() else postInvalidateDelayed(30)
    }

    @TargetApi(Build.VERSION_CODES.TIRAMISU)
    private fun drawShader(canvas: Canvas, breath: Float, g: Float, alpha: Float, boost: Float) {
        val s = (shader as? RuntimeShader) ?: RuntimeShader(Smoke.AURA).also { shader = it }
        s.setFloatUniform("u_dpr", density / SCALE)
        s.setFloatUniform("u_size", fullW / density, fullH / density)
        s.setFloatUniform("u_R", cornerRadiusDp)
        s.setFloatUniform("u_T", REACH_DP)
        s.setFloatUniform("u_ph", ph)
        s.setFloatUniform("u_lapph", lapph)
        s.setFloatUniform("u_breath", breath)
        s.setFloatUniform("u_fade", fade)
        s.setFloatUniform("u_g", g)
        s.setFloatUniform("u_alpha", alpha)
        s.setFloatUniform("u_boost", boost)
        s.setFloatUniform("u_p0", pal[0], pal[1], pal[2])
        s.setFloatUniform("u_p1", pal[3], pal[4], pal[5])
        s.setFloatUniform("u_p2", pal[6], pal[7], pal[8])
        s.setFloatUniform("u_p3", pal[9], pal[10], pal[11])
        paint.shader = s
        paint.style = Paint.Style.FILL
        canvas.drawPath(band, paint)
    }

    /**
     * Android 11 and 12 (no runtime shaders): the four colours as a wheel that turns round the screen, stroked
     * several times along the screen outline, each stroke wider and fainter. Drawn small and scaled up, the strokes
     * melt into one soft glow.
     */
    private fun drawFallback(canvas: Canvas, c: IntArray, breath: Float, alpha: Float) {
        val cx = width / 2f; val cy = height / 2f
        val sw = sweep ?: SweepGradient(cx, cy, intArrayOf(c[0], c[1], c[2], c[3], c[0], c[1], c[2], c[3], c[0]), null).also { sweep = it }
        sweepMatrix.setRotate((lapph * 360f) % 360f, cx, cy)
        sw.setLocalMatrix(sweepMatrix)
        paint.shader = sw
        paint.style = Paint.Style.STROKE
        val k = density / SCALE
        for (i in 0 until LAYERS) {
            val f = i / (LAYERS - 1f)
            paint.strokeWidth = (2.5f + f * f * REACH_DP * 1.9f) * k
            paint.alpha = (255 * fade * alpha * breath * (0.55f * (1f - f) * (1f - f) + 0.04f)).toInt().coerceIn(0, 255)
            canvas.drawPath(outline, paint)
        }
    }

    private companion object {
        const val SCALE = 4
        const val REACH_DP = 30f
        const val LAYERS = 9
    }
}
