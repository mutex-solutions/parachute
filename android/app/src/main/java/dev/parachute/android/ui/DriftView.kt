package dev.parachute.android.ui

import android.annotation.TargetApi
import android.content.Context
import android.graphics.BlendMode
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.RadialGradient
import android.graphics.RectF
import android.graphics.RuntimeShader
import android.graphics.Shader
import android.os.Build
import android.view.View
import kotlin.math.ceil
import kotlin.math.sin

/**
 * Drift: the smoke inside and around the pill, and the pill's shadow (design/tokens.md section 4). [PillView] owns
 * this view, tells it each frame where the pill is, and draws the pill's body under it and the text over it.
 *
 * The view is a third of the screen's resolution in each direction, kept in a hardware layer and scaled up by the
 * compositor; smoke has no sharp edges, so nothing is lost and the shader runs over a ninth of the pixels.
 */
internal class DriftView(context: Context) : View(context) {
    val driver = DriftDriver()
    /** Debug builds: draw the Android 11/12 version on any phone. */
    var forceFallback = false
    var palette = Palette(context)
    /** The pill in window pixels, its corner radius, the mark's centre (window pixels) and the whole pill's opacity. */
    val pill = RectF()
    var radius = 0f
    var markX = 0f; var markY = 0f
    /** The quiet zone: the bounds of text and meta, in window pixels. The smoke stays out of it. */
    val text = RectF()
    var pillAlpha = 1f

    private val density = resources.displayMetrics.density
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private var shader: Any? = null
    private val blobs = arrayOfNulls<RadialGradient>(4)
    private var blobColors: IntArray? = null
    private val blobMatrix = Matrix()

    init {
        setLayerType(LAYER_TYPE_HARDWARE, null)
        pivotX = 0f; pivotY = 0f
        scaleX = SCALE.toFloat(); scaleY = SCALE.toFloat()
    }

    /** Lays the view out over a window of [w] x [h] pixels. */
    fun place(w: Int, h: Int) = layout(0, 0, ceil(w / SCALE.toFloat()).toInt(), ceil(h / SCALE.toFloat()).toInt())

    override fun onDraw(canvas: Canvas) {
        if (pill.isEmpty || pillAlpha <= 0.003f) return
        // A window can be given a software canvas (seen right after a dark/light switch); shaders need the GPU.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && !forceFallback && canvas.isHardwareAccelerated) drawShader(canvas)
        else { if (!canvas.isHardwareAccelerated) android.util.Log.w("ParachuteUi", "software canvas"); drawBlobs(canvas) }
    }

    @TargetApi(Build.VERSION_CODES.TIRAMISU)
    private fun drawShader(canvas: Canvas) {
        val s = (shader as? RuntimeShader) ?: RuntimeShader(Smoke.DRIFT).also { shader = it }
        val d = driver
        val p = d.pal
        s.setFloatUniform("u_dpr", density / SCALE)
        s.setFloatUniform("u_pill", pill.left / density, pill.top / density, pill.width() / density, pill.height() / density)
        s.setFloatUniform("u_rad", minOf(radius, pill.height() / 2f) / density)
        s.setFloatUniform("u_mark", (markX - pill.left) / density, (markY - pill.top) / density)
        s.setFloatUniform(
            "u_text", (text.left - pill.left) / density, (text.top - pill.top) / density,
            (text.right - pill.left) / density, (text.bottom - pill.top) / density,
        )
        s.setFloatUniform("u_H", UNIT_DP)
        s.setFloatUniform("u_ph", d.ph)
        s.setFloatUniform("u_fl", d.fl)
        s.setFloatUniform("u_bandp", d.bandp)
        s.setFloatUniform("u_int", d.intensity * d.veil)
        s.setFloatUniform("u_reach", d.reach)
        s.setFloatUniform("u_warp", d.warp)
        s.setFloatUniform("u_band", d.band)
        s.setFloatUniform("u_calm", d.calm)
        s.setFloatUniform("u_light", if (palette.dark) 0f else 1f)
        s.setFloatUniform("u_ain", if (palette.dark) 0.90f else 0.86f)
        s.setFloatUniform("u_aout", if (palette.dark) 0.42f else 0.52f)
        s.setFloatUniform("u_alpha", pillAlpha)
        s.setFloatUniform("u_shadow", if (palette.dark) 1f else 0.55f)
        s.setFloatUniform("u_trav", d.trav)
        s.setFloatUniform("u_travA", d.travA)
        s.setFloatUniform("u_vivid", d.vivid)
        s.setFloatUniform("u_p0", p[0], p[1], p[2])
        s.setFloatUniform("u_p1", p[3], p[4], p[5])
        s.setFloatUniform("u_p2", p[6], p[7], p[8])
        s.setFloatUniform("u_p3", p[9], p[10], p[11])
        paint.shader = s
        paint.blendMode = null
        paint.alpha = 255
        val m = HALO_DP * density
        canvas.drawRect(
            (pill.left - m) / SCALE, (pill.top - m) / SCALE, (pill.right + m) / SCALE, (pill.bottom + m + 8 * density) / SCALE, paint,
        )
    }

    /**
     * Android 11 and 12 (no runtime shaders): four soft colour blobs that wander on slow loops inside the pill and
     * spill a little over its edge. Radial gradients only, so it is as cheap as drawing four circles.
     */
    private fun drawBlobs(canvas: Canvas) {
        val c = palette.colors(driver.wants())
        if (blobColors !== c) {
            for (i in 0 until 4) blobs[i] = RadialGradient(
                0f, 0f, 1f, intArrayOf(c[i], Palette.withAlpha(c[i], 0.45f), Palette.withAlpha(c[i], 0f)),
                floatArrayOf(0f, 0.45f, 1f), Shader.TileMode.CLAMP,
            )
            blobColors = c
        }
        val d = driver
        val w = pill.width(); val h = pill.height()
        val r = 0.95f * UNIT_DP * density * (0.9f + 0.5f * d.level)
        val span = (0.25f + 0.75f * d.reach.coerceIn(0f, 1f))
        paint.style = Paint.Style.FILL
        paint.blendMode = if (palette.dark) BlendMode.PLUS else BlendMode.SRC_OVER
        for (i in 0 until 4) {
            val x = pill.left + w * span * (0.5f + 0.42f * sin(d.ph * WX[i] + PX[i])) + (1f - span) * (markX - pill.left) * 0.6f
            val y = pill.top + h * (0.5f + 0.38f * sin(d.ph * WY[i] + PY[i]))
            // Wide, flat pools that overlap along the pill: one drifting band, not four separate dots.
            blobMatrix.setScale(r * WIDE / SCALE, r / SCALE)
            blobMatrix.postTranslate(x / SCALE, y / SCALE)
            blobs[i]?.setLocalMatrix(blobMatrix)
            paint.shader = blobs[i]
            paint.color = Color.WHITE
            paint.alpha = (255 * pillAlpha * (if (palette.dark) 0.34f else 0.30f) * d.veil * d.intensity.coerceIn(0f, 1.2f)).toInt().coerceIn(0, 255)
            canvas.drawOval((x - r * WIDE) / SCALE, (y - r) / SCALE, (x + r * WIDE) / SCALE, (y + r) / SCALE, paint)
        }
        paint.blendMode = null
    }

    companion object {
        const val SCALE = 3
        const val WIDE = 2.4f
        /** The pattern unit: the collapsed pill's height in dp. */
        const val UNIT_DP = 48f
        const val HALO_DP = 30f
        private val WX = floatArrayOf(0.31f * 4, 0.23f * 4, 0.41f * 4, 0.17f * 4)
        private val WY = floatArrayOf(0.37f * 4, 0.29f * 4, 0.19f * 4, 0.43f * 4)
        private val PX = floatArrayOf(0f, 1.9f, 3.7f, 5.1f)
        private val PY = floatArrayOf(0.6f, 2.8f, 4.4f, 1.2f)
    }
}
