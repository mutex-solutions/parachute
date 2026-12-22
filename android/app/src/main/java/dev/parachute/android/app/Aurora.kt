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
    private val colors = smoke(context)
    private val base = context.getColor(R.color.surface)
    /** Drift, the brand's smoke, as a shader (Android 13+); older phones draw the blobs below. */
    private val drift: android.graphics.RuntimeShader? =
        if (android.os.Build.VERSION.SDK_INT >= 33) runCatching { android.graphics.RuntimeShader(DRIFT) }.getOrNull() else null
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
        if (drift != null && android.os.Build.VERSION.SDK_INT >= 33) {
            drift.setFloatUniform("uSize", w, h)
            drift.setFloatUniform("uTime", phase.toFloat())
            drift.setFloatUniform("uLevel", shown)
            drift.setFloatUniform("uIntensity", intensity)
            drift.setColorUniform("uBase", base)
            drift.setColorUniform("uA", colors[0])
            drift.setColorUniform("uB", colors[1])
            drift.setColorUniform("uC", colors[2])
            drift.setColorUniform("uD", colors[3])
            paint.shader = drift
            canvas.drawPaint(paint)
            if (!still && isShown) postInvalidateDelayed(33)
            return
        }
        val radius = maxOf(w, h) * (0.55f + 0.18f * shown)
        for (i in 0..3) {
            val cx = w * (0.5f + 0.42f * sin(phase * wx[i] + ax[i]).toFloat())
            val cy = h * (0.5f + 0.38f * sin(phase * wy[i] + ay[i]).toFloat())
            val a = (intensity * (0.62f + 0.35f * shown)).coerceIn(0f, 1f)
            paint.shader = RadialGradient(
                cx, cy, radius,
                intArrayOf(Kit.alpha(colors[i], a), Kit.alpha(colors[i], a * 0.45f), Kit.alpha(colors[i], 0f)),
                floatArrayOf(0f, 0.45f, 1f), Shader.TileMode.CLAMP,
            )
            canvas.drawRect(0f, 0f, w, h, paint)
        }
        if (!still && isShown) postInvalidateDelayed(33)
    }

    companion object {
        /**
         * Drift's "hero" look (LAB/design/spec.md §6.3): slow, folded smoke in the four smoke colours over the
         * surface colour, calm in the middle where the canopy sits and full at the edges. The microphone level
         * pulls the plume inward. Written for this app; the pill has its own, richer Drift.
         */
        private const val DRIFT = """
            uniform float2 uSize; uniform float uTime; uniform float uLevel; uniform float uIntensity;
            layout(color) uniform half4 uBase; layout(color) uniform half4 uA; layout(color) uniform half4 uB;
            layout(color) uniform half4 uC; layout(color) uniform half4 uD;
            float hash(float2 p) { p = fract(p * float2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
            float noise(float2 p) {
                float2 i = floor(p); float2 f = fract(p); f = f * f * (3.0 - 2.0 * f);
                return mix(mix(hash(i), hash(i + float2(1.0, 0.0)), f.x), mix(hash(i + float2(0.0, 1.0)), hash(i + float2(1.0, 1.0)), f.x), f.y);
            }
            float fbm(float2 p) { float v = 0.0; float a = 0.5; for (int i = 0; i < 4; i++) { v += a * noise(p); p = p * 2.03 + float2(17.1, 9.2); a *= 0.5; } return v; }
            half4 main(float2 xy) {
                float2 uv = xy / uSize.y;
                float2 c = float2(uSize.x / uSize.y * 0.5, 0.5);
                float t = uTime;
                float2 q = uv * 1.5 + float2(t * 0.05, -t * 0.03);
                float2 w = float2(fbm(q + float2(0.0, t * 0.07)), fbm(q + float2(5.2, 1.3) - float2(t * 0.06, 0.0)));
                float n = fbm(q + 1.8 * w);
                float n2 = fbm(q * 1.3 - 1.5 * w + 3.7);
                half3 col = mix(uA.rgb, uB.rgb, half(smoothstep(0.3, 0.7, n)));
                col = mix(col, uC.rgb, half(smoothstep(0.4, 0.75, n2) * 0.75));
                col = mix(col, uD.rgb, half(smoothstep(0.5, 0.8, w.x) * 0.45));
                float d = distance(uv, c) / 0.5;
                float edge = smoothstep(0.1, 1.0 - 0.45 * uLevel, d);
                float dens = smoothstep(0.3, 0.72, n * 0.6 + n2 * 0.5);
                float a = clamp(uIntensity * (0.22 + 0.78 * edge) * (0.3 + 0.7 * dens) * (0.9 + 0.4 * uLevel), 0.0, 1.0);
                return half4(mix(uBase.rgb, col, half(a)), 1.0);
            }
        """

        /**
         * The four smoke colours: the phone's Material You accents (res colours smoke_a..d), made to read as smoke.
         * Grey or single-hue wallpapers give dull, near-equal accents, so (tokens.md §1.2, the dedupe rule) a colour
         * whose hue is within 28° of an earlier one is turned by ±40°/80°, and weak colours get more saturation.
         */
        fun smoke(context: Context): IntArray {
            val night = context.resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK == android.content.res.Configuration.UI_MODE_NIGHT_YES
            val ids = intArrayOf(R.color.smoke_a, R.color.smoke_b, R.color.smoke_c, R.color.smoke_d)
            val turns = floatArrayOf(0f, 40f, -40f, 80f)
            val hues = ArrayList<Float>()
            return IntArray(4) { i ->
                val hsv = FloatArray(3)
                android.graphics.Color.colorToHSV(context.getColor(ids[i]), hsv)
                if (i > 0 && hues.any { d -> Math.abs(((hsv[0] - d + 540f) % 360f) - 180f) < 28f }) hsv[0] = (hues[0] + turns[i] + 360f) % 360f
                hues.add(hsv[0])
                hsv[1] = hsv[1].coerceAtLeast(if (night) 0.55f else 0.62f)
                hsv[2] = if (night) hsv[2].coerceAtLeast(0.92f) else hsv[2].coerceIn(0.70f, 0.90f)
                android.graphics.Color.HSVToColor(hsv)
            }
        }
    }

    override fun onVisibilityAggregated(isVisible: Boolean) {
        super.onVisibilityAggregated(isVisible)
        last = 0
        if (isVisible) invalidate()
    }
}
