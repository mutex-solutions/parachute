// SPDX-License-Identifier: MIT OR Apache-2.0
// Origin: the shaders are an AGSL port of Parachute's reference effects (design/mock/effect.js, MIT OR Apache-2.0).
// The simplex noise function `snoise` is from "webgl-noise" by Ian McEwan (Ashima Arts) and Stefan Gustavson,
// https://github.com/ashima/webgl-noise, MIT licence (see NOTICE).
package dev.parachute.android.ui

import kotlin.math.exp
import kotlin.math.pow

/**
 * The AGSL programs (Android 13+) of Parachute's look. **Drift** is the coloured smoke inside and around the pill:
 * low-frequency simplex noise, warped twice by itself, mapped to four colours and masked by a plume that starts at
 * the mark. **Aura** is the same smoke bent round the screen edge while the agent is in charge. Both are drawn into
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
        float fbm2(float2 p) { float a = 0.5; float s = 0.0; for (int i = 0; i < 2; i++) { s += a * snoise(p); p = p * 2.02 + float2(17.1, 3.7); a *= 0.5; } return s; }
        float sdRoundRect(float2 p, float2 hs, float r) { float2 q = abs(p) - hs + r; return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r; }
        float3 toSrgb(float3 c) { return pow(max(c, 0.0), float3(1.0 / 2.2)); }
    """

    /**
     * Drift. Three layers: ATMOSPHERE (a soft colour volume around the mark), PLUME (one broad curl that leaves the
     * canopy and runs along the pill's edges) and LIGHT (a thin luminous crest on part of the rim). The text zone
     * (u_text) stays quiet. Lengths are in dp ("u"); u_dpr = layer pixels per dp; colours are linear RGB; the
     * output is premultiplied. Parachute's addition to the reference: the pill's soft shadow (u_shadow), so one
     * pass draws everything that lies outside the pill's body.
     */
    const val DRIFT = """
        uniform float u_dpr;
        uniform float4 u_pill;
        uniform float u_rad;
        uniform float2 u_mark;
        uniform float4 u_text;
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
        uniform float u_trav;
        uniform float u_travA;
        uniform float u_vivid;
        uniform float3 u_p0;
        uniform float3 u_p1;
        uniform float3 u_p2;
        uniform float3 u_p3;
    """ + NOISE + """
        float fbm3(float2 p) { float a = 0.62; float s = 0.0; for (int i = 0; i < 3; i++) { s += a * snoise(p); p = p * 1.9 + float2(17.1, 3.7); a *= 0.32; } return s; }
        half4 main(float2 xy) {
            float2 pos = xy / u_dpr - u_pill.xy;
            float2 hs = u_pill.zw * 0.5;
            float sd = sdRoundRect(pos - hs, hs, u_rad);
            if (sd > 38.0) { return half4(0.0); }
            // The pill's shadow: soft, a little below, only outside the body.
            float s1 = max(sdRoundRect(pos - hs - float2(0.0, 2.0), hs, u_rad), 0.0);
            float s2 = max(sdRoundRect(pos - hs - float2(0.0, 7.0), hs, u_rad), 0.0);
            float shadow = u_shadow * (0.22 * exp(-s1 * s1 / 18.0) + 0.16 * exp(-s2 * s2 / 200.0)) * smoothstep(-0.5, 1.0, sd) * u_alpha;
            float xn = pos.x / u_pill.z;
            float2 uv = pos / u_H;
            float2 p = uv * float2(0.18, 0.29) + float2(-u_fl, 0.0);
            float2 q = float2(fbm2(p + float2(0.0, 0.21 * u_ph)), fbm2(p + float2(5.2, 1.3) + float2(-0.17 * u_ph, 0.0)));
            float2 r = float2(fbm2(p + u_warp * q + float2(1.7, 9.2) + 0.150 * u_ph), fbm2(p + u_warp * q + float2(8.3, 2.8) - 0.126 * u_ph));
            float f = fbm3(p + u_warp * r);
            float d = clamp(0.5 + 0.66 * f, 0.0, 1.0);
            // Colour: the accent about 60 %, the second colour about 30 %, the rest about 10 %.
            float3 col = mix(u_p0, u_p1, 0.80 * smoothstep(0.42, 0.95, 0.5 + 0.9 * q.x));
            col = mix(col, u_p2, 0.55 * smoothstep(0.55, 0.98, 0.5 + 0.9 * r.y));
            col = mix(col, u_p3, 0.35 * smoothstep(0.60, 1.00, d));
            col *= mix(1.0 + 0.40 * d, 1.0 - 0.08 * d, u_light);
            float lum = dot(col, float3(0.2126, 0.7152, 0.0722));
            col = max(mix(float3(lum), col, mix(1.16 + 0.60 * u_vivid, 1.24 + 0.15 * u_vivid, u_light)), 0.0);
            float wisp = smoothstep(0.05, 0.95, d);
            // ATMOSPHERE: brightest just above and behind the dome.
            float2 dm = pos - (u_mark + float2(0.0, -0.10 * u_H));
            float knot = exp(-dot(dm, dm) / pow(0.85 * u_H, 2.0));
            // PLUME: a front that reaches across the pill, heavier along the lower edge.
            float edgeX = u_reach + 0.10 * q.y;
            float plume = 1.0 - smoothstep(edgeX - 0.32, edgeX + 0.04, xn);
            float bx = (xn - fract(u_bandp)) / 0.20;
            float bandm = mix(1.0, 0.30 + 0.70 * exp(-bx * bx), u_band);
            float lower = mix(0.72, 1.0, smoothstep(0.15, 0.95, pos.y / u_pill.w));
            float expand = clamp((u_pill.w - u_H) / 30.0, 0.0, 1.0);
            // A second luminous end behind the control (rows only).
            float endc = exp(-max(u_pill.z - pos.x, 0.0) / (1.1 * u_H)) * (1.0 - expand);
            float body = max(knot * 0.9, plume * bandm * lower * (1.0 + 0.22 * endc));
            // Quiet centre: smoke hugs the edges, almost none behind the text.
            float floorA = mix(0.24, 0.07, expand);
            float rimw = mix(1.0, floorA + (1.0 - floorA) * exp(sd / (0.36 * u_H)), u_calm);
            float2 tq = max(max(u_text.xy - pos, pos - u_text.zw), 0.0);
            float textQuiet = mix(1.0, mix(0.50, 1.0, smoothstep(0.0, 26.0, length(tq))), u_calm);
            float aIn = u_int * body * max(rimw, 0.55 * endc * plume) * textQuiet * (0.35 + 0.65 * wisp) * u_ain;
            aIn = max(aIn, u_int * knot * 0.72 * u_ain * (0.6 + 0.4 * wisp));
            // FOLD: the one recognisable gesture. The canopy releases a ribbon of smoke that runs along the lower
            // edge and dissolves; a fainter one runs along the top.
            float sx = (pos.x - u_mark.x) / u_H;
            float Lf = mix(1.6, 2.4, 0.5 + 0.5 * q.y) * clamp(u_reach + 0.35, 0.0, 1.2);
            float yc = u_pill.w - 0.24 * u_H + 0.07 * u_H * r.x;
            float thk = mix(0.20, 0.11, clamp(sx / max(Lf, 0.01), 0.0, 1.0)) * u_H;
            float fy = (pos.y - yc) / thk;
            float fold = exp(-fy * fy) * smoothstep(-0.2, 0.5, sx) * (1.0 - smoothstep(0.55 * Lf, Lf, sx));
            float yc2 = 0.20 * u_H + 0.05 * u_H * q.x;
            float fy2 = (pos.y - yc2) / (0.11 * u_H);
            float sx2 = sx - 0.5;
            float fold2 = 0.35 * exp(-fy2 * fy2) * smoothstep(0.0, 0.6, sx2) * (1.0 - smoothstep(0.5 * Lf, 0.9 * Lf, sx2));
            float foldA = (fold + fold2) * (1.0 - 0.8 * expand) * u_calm * min(u_int, 1.1) * (0.55 + 0.45 * wisp) * mix(0.62, 0.50, u_light);
            aIn = max(aIn, foldA * u_ain);
            // LIGHT: a thin rim, luminous only where the plume folds; while working a crest travels along the lower
            // rim from the canopy and dissolves before Stop.
            float rim = smoothstep(1.1, 0.15, abs(sd + 0.7));
            float crest = 0.22 + 0.78 * smoothstep(0.50, 0.85, d);
            float tc = u_mark.x + u_trav * (0.80 * u_pill.z - u_mark.x);
            float tx = (pos.x - tc) / (0.055 * u_pill.z);
            crest = min(1.0, crest + u_travA * 1.1 * exp(-tx * tx) * sin(3.14159265 * u_trav) * smoothstep(0.35, 0.9, pos.y / u_pill.w));
            aIn = max(aIn, rim * crest * mix(0.80, 0.60, u_light) * min(u_int, 1.0) * max(knot, plume));
            float aOut = u_int * max(knot, plume * bandm) * (0.45 + 0.55 * wisp) * u_aout * exp(-max(sd, 0.0) / 9.0);
            aOut *= 1.0 - 0.18 * smoothstep(0.4, 0.9, pos.y / u_pill.w);   // lower halo a little weaker everywhere
            // Less halo under the middle: the pill must not look welded to the app below.
            aOut *= 1.0 - 0.30 * smoothstep(0.5, 0.8, pos.y / u_pill.w) * smoothstep(0.20, 0.30, xn) * (1.0 - smoothstep(0.70, 0.80, xn));
            float inside = smoothstep(0.5, -0.5, sd);
            float a = clamp(mix(aOut, aIn, inside), 0.0, 1.0) * u_alpha;
            return half4(half3(toSrgb(col) * a), half(a + shadow * (1.0 - a)));
        }
    """

    /**
     * Aura. u_size = the screen, u_origin = where this strip starts on it, u_R = the corner radius, u_T = the
     * reach, all in dp. Two or three larger pools of light travel round a quiet perimeter.
     */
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
        uniform float u_poolMin;
        uniform float u_sat;
        uniform float u_wide;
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
            if (dIn > T * 1.6 || dIn < -6.0) { return half4(0.0); }
            // Outside the screen's corner curve the light fades over a few dp instead of ending on a hard, stepped line.
            float edge = smoothstep(-5.0, 0.0, dIn);
            dIn = max(dIn, 0.0);
            float th = atan(pos.y - c.y, (pos.x - c.x) * u_size.y / u_size.x);
            float s = th / 6.2831853 + 0.5;
            float2 ring = float2(cos(th), sin(th));
            float n1 = fbm2(ring * 1.6 + float2(0.13 * u_ph, -0.09 * u_ph));
            float n2 = snoise(pos * 0.011 + float2(0.07 * u_ph, -0.05 * u_ph));
            float reach = T * (0.55 + 0.45 * (0.5 + 0.5 * n1));
            float pools = u_poolMin + (1.0 - u_poolMin) * smoothstep(-0.25, 0.55, n1);
            // The core line is 2.6 dp wide, not the reference's 1.8: this layer has a quarter of the resolution.
            float I = 0.90 * exp(-dIn / 2.6) + (0.60 * exp(-dIn / (0.26 * reach)) + u_wide * exp(-dIn / (0.62 * reach))) * pools;
            float2 cq = abs(pos - c) / c;
            I *= 1.0 - 0.18 * smoothstep(0.80, 1.0, min(cq.x, cq.y));
            I *= smoothstep(T * 1.6, T * 0.6, dIn) * edge;
            float fromTop = abs(atan(pos.x - c.x, -(pos.y - c.y) * u_size.x / u_size.y)) / 3.14159265;
            float reveal = 1.0 - smoothstep(u_g - 0.18, u_g, fromTop);
            I *= (0.80 + 0.20 * n2) * u_breath * u_fade * reveal;
            float3 col = ramp4(2.0 * s + u_lapph + 0.10 * n1);
            float lum = dot(col, float3(0.2126, 0.7152, 0.0722));
            col = max(mix(float3(lum), col, u_sat), 0.0);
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
    var intensity = 0f; var reach = 0f; var warp = 0.45f; var flow = 0f; var speed = 0.3f; var band = 0f; var calm = 1f
    var ph = (Math.random() * 40).toFloat(); var fl = 0f; var bandp = 0f
    /** The crest that travels along the rim while working: its place (0..1) and how much of it shows. */
    var trav = 0f; var travA = 0f
    /** Stronger colour, same opacity, while it thinks or works: many thin layers of smoke otherwise mix to grey. */
    var vivid = 0f
    /** How much of the smoke shows: little while a card closes, so it is never an empty smoky box. */
    var veil = 1f
    var closing = false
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
        var ti = 0f; var tr = 0f; var tw = 0.45f; var tf = 0f; var ts = 0.3f; var tb = 0f; var tc = 1f
        when (preset) {
            DriftPreset.OPEN -> { ti = (t / 0.42f).coerceIn(0f, 1f); tr = lerp(0.25f, 1f, t / 0.42f); tw = 0.55f; ts = 1.6f; tc = 0f }
            DriftPreset.LISTEN -> { ti = 0.70f + 0.55f * level; tr = 0.30f + 0.75f * levelSlow; tw = 0.45f + 0.45f * level; ts = 0.9f + 1.8f * level }
            DriftPreset.HEARD -> { ti = 0.65f; tr = 0.22f; tw = 0.50f; ts = 0.6f }
            DriftPreset.THINK -> { ti = 0.85f; tr = 1.05f; tw = 0.56f; tf = 0.04f; ts = 0.9f; tb = 1f }
            DriftPreset.ASK -> { ti = 0.55f; tr = 1.05f; ts = 0.35f }
            DriftPreset.APPROVE -> { ti = 0.62f; tr = 1.05f; ts = 0.35f }
            DriftPreset.WORK -> { ti = 0.90f; tr = 1.05f; tw = 0.56f; tf = 0.10f; ts = 1f }
            DriftPreset.ERROR -> { ti = lerp(1.2f, 0.6f, t / 0.5f); tr = lerp(1.05f, 0.25f, (t - 0.5f) / 0.9f); tw = 0.65f; ts = 0.5f }
            DriftPreset.DONE -> { ti = lerp(1.25f, 0.60f, t / 0.9f); tr = lerp(1.05f, 0.10f, (t - 0.15f) / 0.85f); ts = lerp(1f, 0.2f, t / 1.2f) }
            DriftPreset.IDLE -> { ti = 0.55f; tr = 0f; ts = 0.25f }
            DriftPreset.CLOSE -> { ti = 0f; tr = 0f; ts = 2f }
        }
        if (reduce) {
            ts = 0f; tf = 0f; tb = 0f
            if (preset == DriftPreset.LISTEN) { ti = 0.55f + 0.45f * level; tr = 1f; tw = 0.45f }
        }
        intensity = Smoke.follow(intensity, ti, dt, 0.08f)
        reach = Smoke.follow(reach, tr, dt, TAU); warp = Smoke.follow(warp, tw, dt, TAU)
        flow = Smoke.follow(flow, tf, dt, TAU); speed = Smoke.follow(speed, ts, dt, TAU)
        band = Smoke.follow(band, tb, dt, TAU); calm = Smoke.follow(calm, tc, dt, TAU)
        ph += dt * speed; fl += dt * flow; bandp += dt / 2.4f
        if (!reduce) trav = (trav + dt / 3.2f) % 1f
        travA = Smoke.follow(travA, if (preset == DriftPreset.WORK && !reduce) 1f else 0f, dt, 0.3f)
        vivid = Smoke.follow(vivid, if (preset == DriftPreset.WORK || preset == DriftPreset.THINK) 1f else 0f, dt, TAU)
        veil = Smoke.follow(veil, if (closing && !reduce) 0.2f else 1f, dt, if (closing) 0.02f else 0.10f)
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
