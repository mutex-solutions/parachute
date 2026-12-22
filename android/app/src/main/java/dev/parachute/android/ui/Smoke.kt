// SPDX-License-Identifier: MIT OR Apache-2.0
// Origin: the shaders are an AGSL port of Parachute's reference effects (design/mock/effect.js, MIT OR Apache-2.0).
// The simplex noise function `snoise` is from "webgl-noise" by Ian McEwan (Ashima Arts) and Stefan Gustavson,
// https://github.com/ashima/webgl-noise, MIT licence (see NOTICE).
package dev.parachute.android.ui

import kotlin.math.exp
import kotlin.math.pow

/**
 * The AGSL programs (Android 13+) of Parachute's look. **Drift** is the coloured smoke inside and around the pill:
 * fractal simplex noise, warped twice by itself, mapped to four colours and masked by a plume that starts at the
 * mark. **Aura** is the same smoke bent round the screen edge while the agent is in charge. Both are drawn into
 * small off-screen layers (a third or a quarter of the screen's resolution) and scaled up, which smoke hides
 * completely, so the cost stays far below a millisecond of GPU time per frame.
 */
internal object Smoke {
    private const val NOISE = """
        float3 mod289(float3 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
        float2 mod289(float2 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
        float3 permute(float3 x) { return mod289(((x * 34.0) + 1.0) * x); }
        float snoise(float2 v) {
            const float4 C = float4(0.211324865405187, 0.366025403784439, -0.577350269189626, 0.024390243902439);
            float2 i = floor(v + dot(v, C.yy));
            float2 x0 = v - i + dot(i, C.xx);
            float2 i1 = (x0.x > x0.y) ? float2(1.0, 0.0) : float2(0.0, 1.0);
            float4 x12 = x0.xyxy + C.xxzz;
            x12.xy -= i1;
            i = mod289(i);
            float3 p = permute(permute(i.y + float3(0.0, i1.y, 1.0)) + i.x + float3(0.0, i1.x, 1.0));
            float3 m = max(0.5 - float3(dot(x0, x0), dot(x12.xy, x12.xy), dot(x12.zw, x12.zw)), 0.0);
            m = m * m; m = m * m;
            float3 x = 2.0 * fract(p * C.www) - 1.0;
            float3 h = abs(x) - 0.5;
            float3 ox = floor(x + 0.5);
            float3 a0 = x - ox;
            m *= 1.79284291400159 - 0.85373472095314 * (a0 * a0 + h * h);
            float3 g;
            g.x = a0.x * x0.x + h.x * x0.y;
            g.yz = a0.yz * x12.xz + h.yz * x12.yw;
            return 130.0 * dot(m, g);
        }
        float fbm4(float2 p) { float a = 0.5; float s = 0.0; for (int i = 0; i < 4; i++) { s += a * snoise(p); p = p * 2.02 + float2(17.1, 3.7); a *= 0.5; } return s; }
        float fbm3(float2 p) { float a = 0.5; float s = 0.0; for (int i = 0; i < 3; i++) { s += a * snoise(p); p = p * 2.02 + float2(17.1, 3.7); a *= 0.5; } return s; }
        float fbm2(float2 p) { float a = 0.5; float s = 0.0; for (int i = 0; i < 2; i++) { s += a * snoise(p); p = p * 2.02 + float2(17.1, 3.7); a *= 0.5; } return s; }
        float sdRoundRect(float2 p, float2 hs, float r) { float2 q = abs(p) - hs + r; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r; }
        float3 toSrgb(float3 c) { return pow(max(c, 0.0), float3(1.0 / 2.2)); }
    """

    /** Drift. Lengths are in dp ("u"); u_dpr = layer pixels per dp. Colours are linear RGB. Output is premultiplied. */
    const val DRIFT = """
        uniform float u_dpr;
        uniform float4 u_pill;
        uniform float u_rad;
        uniform float2 u_mark;
        uniform float u_H;
        uniform float u_ph;
        uniform float u_fl;
        uniform float u_bandp;
        uniform float u_int;
        uniform float u_reach;
        uniform float u_warp;
        uniform float u_band;
        uniform float u_calm;
        uniform float u_light;
        uniform float u_ain;
        uniform float u_aout;
        uniform float u_alpha;
        uniform float u_shadow;
        uniform float3 u_p0;
        uniform float3 u_p1;
        uniform float3 u_p2;
        uniform float3 u_p3;
    """ + NOISE + """
        half4 main(float2 xy) {
            float2 pos = xy / u_dpr - u_pill.xy;
            float2 hs = u_pill.zw * 0.5;
            float sd = sdRoundRect(pos - hs, hs, u_rad);
            if (sd > 38.0) { return half4(0.0); }
            // The pill's shadow: soft, a little below, only outside the body.
            float ss = max(sdRoundRect(pos - hs - float2(0.0, 4.0), hs, u_rad), 0.0);
            float shadow = u_shadow * exp(-ss * ss / 200.0) * smoothstep(-0.5, 1.0, sd) * u_alpha;
            float xn = pos.x / u_pill.z;
            float2 uv = pos / u_H;
            float2 p = uv * 0.52 + float2(-u_fl, 0.0);
            // The warp fields are kept broad and gentle (two octaves, lowered frequency and strength): that gives the
            // long silky ribbons of the reference renders and stays smooth in a layer of a third of the resolution.
            float2 q = 0.40 * float2(fbm2(0.5 * (p + float2(0.0, 0.21 * u_ph))), fbm2(0.5 * (p + float2(5.2, 1.3) + float2(-0.17 * u_ph, 0.0))));
            float2 r = 0.38 * float2(fbm2(0.6 * (p + u_warp * q + float2(1.7, 9.2) + 0.150 * u_ph)), fbm2(0.6 * (p + u_warp * q + float2(8.3, 2.8) - 0.126 * u_ph)));
            float f = fbm2(p + u_warp * r);
            float d = clamp(0.5 + 0.72 * f, 0.0, 1.0);
            float3 col = mix(u_p0, u_p1, smoothstep(0.15, 0.85, 0.5 + 3.4 * q.x));
            col = mix(col, u_p2, 0.85 * smoothstep(0.30, 0.90, 0.5 + 3.2 * r.y));
            col = mix(col, u_p3, 0.75 * smoothstep(0.62, 0.98, d));
            col *= mix(0.85 + 0.35 * d, 1.0 - 0.10 * d, u_light);
            float wisp = smoothstep(0.26, 0.92, d);
            float2 dm = pos - u_mark;
            float knot = exp(-dot(dm, dm) / pow(0.62 * u_H, 2.0));
            float edgeX = u_reach + 0.25 * q.y;
            float plume = 1.0 - smoothstep(edgeX - 0.32, edgeX + 0.04, xn);
            float bx = (xn - fract(u_bandp)) / 0.20;
            float bandm = mix(1.0, 0.30 + 0.70 * exp(-bx * bx), u_band);
            float body = max(knot, plume * bandm);
            float rimw = mix(1.0, 0.42 + 0.58 * pow(abs(2.0 * pos.y / u_pill.w - 1.0), 1.6), u_calm);
            float aIn = u_int * body * rimw * wisp * u_ain;
            float rim = smoothstep(1.4, 0.2, abs(sd + 0.75));
            aIn = max(aIn, rim * mix(0.70, 0.55, u_light) * min(u_int, 1.0) * max(knot, plume));
            float aOut = u_int * body * (0.55 + 0.45 * wisp) * u_aout * exp(-max(sd, 0.0) / 9.0);
            float inside = smoothstep(0.5, -0.5, sd);
            float a = clamp(mix(aOut, aIn, inside), 0.0, 1.0) * u_alpha;
            return half4(half3(toSrgb(col) * a), half(a + shadow * (1.0 - a)));
        }
    """

    /** Aura. u_size = the screen, u_origin = where this strip starts on it, u_R = corner radius, u_T = reach, all in dp. */
    const val AURA = """
        uniform float u_dpr;
        uniform float2 u_origin;
        uniform float2 u_size;
        uniform float u_R;
        uniform float u_T;
        uniform float u_ph;
        uniform float u_lapph;
        uniform float u_breath;
        uniform float u_fade;
        uniform float u_g;
        uniform float u_alpha;
        uniform float u_boost;
        uniform float3 u_p0;
        uniform float3 u_p1;
        uniform float3 u_p2;
        uniform float3 u_p3;
    """ + NOISE + """
        float3 ramp4(float t) {
            t = fract(t) * 4.0;
            float k = smoothstep(0.0, 1.0, fract(t));
            if (t < 1.0) { return mix(u_p0, u_p1, k); }
            if (t < 2.0) { return mix(u_p1, u_p2, k); }
            if (t < 3.0) { return mix(u_p2, u_p3, k); }
            return mix(u_p3, u_p0, k);
        }
        half4 main(float2 xy) {
            float2 pos = xy / u_dpr + u_origin;
            float2 c = u_size * 0.5;
            float dIn = -sdRoundRect(pos - c, c, u_R);
            float T = u_T * u_boost;
            if (dIn > T * 1.3 || dIn < -1.0) { return half4(0.0); }
            float th = atan(pos.y - c.y, (pos.x - c.x) * u_size.y / u_size.x);
            float s = th / 6.2831853 + 0.5;
            float2 ring = float2(cos(th), sin(th));
            float n1 = fbm2(ring * 1.6 + float2(0.13 * u_ph, -0.09 * u_ph));
            float n2 = snoise(pos * 0.011 + float2(0.07 * u_ph, -0.05 * u_ph));
            float reach = T * (0.55 + 0.45 * (0.5 + 0.5 * n1));
            // A little wider than the reference numbers: this layer has a quarter of the resolution, which would starve a 1.6 dp line.
            float I = 0.85 * exp(-dIn / 2.6) + 0.55 * exp(-dIn / (0.26 * reach)) + 0.30 * exp(-dIn / (0.70 * reach));
            float fromTop = abs(atan(pos.x - c.x, -(pos.y - c.y) * u_size.x / u_size.y)) / 3.14159265;
            float reveal = 1.0 - smoothstep(u_g - 0.18, u_g, fromTop);
            I *= (0.80 + 0.20 * n2) * u_breath * u_fade * reveal;
            float3 col = ramp4(2.0 * s + u_lapph + 0.10 * n1);
            float a = min(I, 0.92) * u_alpha;
            return half4(half3(toSrgb(col) * a), half(a));
        }
    """

    /** An sRGB colour int as linear RGB floats, as the shaders expect. */
    fun linear(color: Int, out: FloatArray, at: Int) {
        out[at] = (((color shr 16) and 0xFF) / 255f).pow(2.2f)
        out[at + 1] = (((color shr 8) and 0xFF) / 255f).pow(2.2f)
        out[at + 2] = ((color and 0xFF) / 255f).pow(2.2f)
    }

    /** Moves [cur] towards [target] with time constant [tau] seconds (a one-pole follower). */
    fun follow(cur: Float, target: Float, dt: Float, tau: Float): Float =
        if (tau <= 0f) target else cur + (target - cur) * (1f - exp(-dt / tau))
}

/** The smoke presets of the states (design/tokens.md section 4.6). */
internal enum class DriftPreset { OPEN, LISTEN, HEARD, THINK, ASK, APPROVE, WORK, ERROR, DONE, IDLE, CLOSE }

/** Which of the palettes a preset uses. */
internal enum class PaletteKind { SMOKE, WARN, OK, ERR }

/**
 * The moving numbers of Drift: follows the preset of the current state, the microphone level, and integrates the
 * phases, exactly as the reference driver does. Call [frame] once per drawn frame, then read the fields.
 */
internal class DriftDriver {
    var preset = DriftPreset.IDLE
        private set
    var intensity = 0f; var reach = 0f; var warp = 2.4f; var flow = 0f; var speed = 0.3f; var band = 0f; var calm = 1f
    var ph = (Math.random() * 40).toFloat(); var fl = 0f; var bandp = 0f
    /** Fast and slow followers of the voice level. */
    var level = 0f; var levelSlow = 0f
    var raw = 0f
    var reduce = false
    val pal = FloatArray(12)
    private var palReady = false
    private var t = 0f

    fun set(p: DriftPreset) { if (p != preset) { preset = p; t = 0f } }

    private fun lerp(a: Float, b: Float, k: Float) = a + (b - a) * k.coerceIn(0f, 1f)

    /** Which palette the preset wants right now. */
    fun wants(): PaletteKind = when (preset) {
        DriftPreset.APPROVE -> PaletteKind.WARN
        DriftPreset.ERROR -> PaletteKind.ERR
        DriftPreset.DONE -> if (t < 2.4f) PaletteKind.OK else PaletteKind.SMOKE
        else -> PaletteKind.SMOKE
    }

    /** [colors] = the four colours of the palette [wants] asked for. */
    fun frame(dtIn: Float, colors: IntArray) {
        val dt = dtIn.coerceIn(0f, 0.05f)
        t += dt
        level = Smoke.follow(level, raw, dt, if (raw > level) 0.040f else 0.180f)
        levelSlow = Smoke.follow(levelSlow, level, dt, if (level > levelSlow) 0.120f else 0.650f)
        var ti = 0f; var tr = 0f; var tw = 2.4f; var tf = 0f; var ts = 0.3f; var tb = 0f; var tc = 1f
        when (preset) {
            DriftPreset.OPEN -> { ti = (t / 0.42f).coerceIn(0f, 1f); tr = lerp(0.25f, 1f, t / 0.42f); tw = 3f; ts = 1.6f; tc = 0f }
            DriftPreset.LISTEN -> { ti = 0.62f + 0.55f * level; tr = 0.30f + 0.75f * levelSlow; tw = 2.6f + 2.2f * level; ts = 0.9f + 1.8f * level }
            DriftPreset.HEARD -> { ti = 0.60f; tr = 0.22f; tw = 2.6f; ts = 0.6f }
            DriftPreset.THINK -> { ti = 0.80f; tr = 1.05f; tw = 3f; tf = 0.05f; ts = 0.9f; tb = 1f }
            DriftPreset.ASK -> { ti = 0.55f; tr = 1.05f; ts = 0.35f }
            DriftPreset.APPROVE -> { ti = 0.62f; tr = 1.05f; ts = 0.35f }
            DriftPreset.WORK -> { ti = 0.85f; tr = 1.05f; tw = 3.2f; tf = 0.22f; ts = 1f }
            DriftPreset.ERROR -> { ti = lerp(1.2f, 0.6f, t / 0.5f); tr = 1.05f; tw = 3.6f; ts = 0.5f }
            DriftPreset.DONE -> { ti = lerp(1.25f, 0.55f, t / 1.2f); tr = lerp(1.05f, 0.22f, (t - 0.6f) / 1.6f); ts = lerp(1f, 0.2f, t / 1.2f) }
            DriftPreset.IDLE -> { ti = 0.50f; tr = 0f; ts = 0.25f }
            DriftPreset.CLOSE -> { ti = 0f; tr = 0f; ts = 2f }
        }
        if (reduce) {
            ts = 0f; tf = 0f; tb = 0f
            if (preset == DriftPreset.LISTEN) { ti = 0.55f + 0.45f * level; tr = 1f; tw = 2.6f }
        }
        intensity = Smoke.follow(intensity, ti, dt, 0.08f)
        reach = Smoke.follow(reach, tr, dt, TAU); warp = Smoke.follow(warp, tw, dt, TAU)
        flow = Smoke.follow(flow, tf, dt, TAU); speed = Smoke.follow(speed, ts, dt, TAU)
        band = Smoke.follow(band, tb, dt, TAU); calm = Smoke.follow(calm, tc, dt, TAU)
        ph += dt * speed; fl += dt * flow; bandp += dt / 2.4f
        val want = FloatArray(12)
        for (i in 0 until 4) Smoke.linear(colors[i], want, i * 3)
        if (!palReady) { want.copyInto(pal); palReady = true }
        for (i in 0 until 12) pal[i] = Smoke.follow(pal[i], want[i], dt, 0.16f)
    }

    /** True once the smoke has settled enough that a lower frame rate does not show. */
    val calmNow: Boolean get() = preset == DriftPreset.IDLE || (preset == DriftPreset.DONE && t > 3f) ||
        (preset == DriftPreset.ERROR && t > 3f)

    private companion object { const val TAU = 0.20f }
}
