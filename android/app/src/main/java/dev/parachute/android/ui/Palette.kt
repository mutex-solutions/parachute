package dev.parachute.android.ui

import android.content.Context
import android.content.res.Configuration
import android.graphics.Color
import android.os.Build
import android.provider.Settings
import kotlin.math.abs

/**
 * The colour tokens of the pill, the smoke and the edge glow (design/tokens.md section 1.2). On Android 12+ they
 * come from the phone's Material You palette, so Parachute looks at home with every wallpaper; below that, from
 * Parachute's own "Dusk" palette. Built again whenever the configuration changes (dark/light, new wallpaper).
 */
class Palette(context: Context) {
    val dark: Boolean =
        context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK == Configuration.UI_MODE_NIGHT_YES

    /** The pill's body, a little see-through. */
    val surface: Int
    val onSurface: Int
    /** Secondary text (86 %) and meta text (76 %). */
    val onSurface2: Int
    val onSurface3: Int
    val hairline: Int
    /** Control fills: resting and pressed. */
    val fill: Int
    val fillPress: Int
    /** The Allow / Okay button: inverted, always the highest contrast. */
    val primary: Int
    val onPrimary: Int
    /** The four Drift colours, and the status palettes derived from them. */
    val smoke: IntArray
    /** The four colours of the edge glow while working. */
    val glow: IntArray
    val okSmoke: IntArray
    val warnSmoke: IntArray
    val errSmoke: IntArray
    val ok: Int = if (dark) 0xFF6DDC9A.toInt() else 0xFF1F9D57.toInt()
    val warn: Int = if (dark) 0xFFFFC66B.toInt() else 0xFFB97400.toInt()
    val err: Int = if (dark) 0xFFFF7D8A.toInt() else 0xFFC7253E.toInt()

    init {
        val dynamic = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
        fun sys(id: Int, fallback: Int) = if (dynamic) runCatching { context.getColor(id) }.getOrDefault(fallback) else fallback
        val body: Int
        val raw: IntArray
        if (dark) {
            // A step lighter than the darkest neutral: dark apps use that one as their background, and the pill
            // must stand off them.
            body = mix(sys(android.R.color.system_neutral1_900, 0xFF16161E.toInt()), sys(android.R.color.system_neutral1_800, 0xFF2A2A33.toInt()), 0.6f)
            onSurface = sys(android.R.color.system_neutral1_50, 0xFFECEBF5.toInt())
            raw = intArrayOf(
                sys(android.R.color.system_accent1_300, DUSK_DARK[0]), sys(android.R.color.system_accent3_300, DUSK_DARK[1]),
                sys(android.R.color.system_accent2_200, DUSK_DARK[2]), sys(android.R.color.system_accent1_100, DUSK_DARK[3]),
            )
        } else {
            body = sys(android.R.color.system_neutral1_50, 0xFFF6F5FA.toInt())
            onSurface = sys(android.R.color.system_neutral1_900, 0xFF1B1B22.toInt())
            raw = intArrayOf(
                sys(android.R.color.system_accent1_600, DUSK_LIGHT[0]), sys(android.R.color.system_accent3_500, DUSK_LIGHT[1]),
                sys(android.R.color.system_accent2_500, DUSK_LIGHT[2]), sys(android.R.color.system_accent3_300, DUSK_LIGHT[3]),
            )
        }
        surface = withAlpha(body, 0.97f)
        onSurface2 = withAlpha(onSurface, 0.86f)
        onSurface3 = withAlpha(onSurface, 0.76f)
        hairline = withAlpha(onSurface, 0.17f)
        fill = withAlpha(onSurface, 0.09f)
        fillPress = withAlpha(onSurface, 0.22f)
        // The one filled button (Start, Send): the wallpaper's own accent, as a Material You filled button.
        primary = if (dark) sys(android.R.color.system_accent1_200, onSurface) else sys(android.R.color.system_accent1_600, onSurface)
        onPrimary = if (dark) sys(android.R.color.system_accent1_800, body) else 0xFFFFFFFF.toInt()
        smoke = dedupe(raw)
        // The edge glow is one calm band in the wallpaper's own hue: tones of the first two accents only (the
        // third accent is a far hue, which reads as stray blobs when it is spread round a whole screen).
        glow = if (dark) intArrayOf(
            raw[0], sys(android.R.color.system_accent1_200, raw[3]), sys(android.R.color.system_accent2_200, raw[2]), raw[3],
        ) else intArrayOf(
            sys(android.R.color.system_accent1_500, raw[0]), sys(android.R.color.system_accent1_400, raw[0]), sys(android.R.color.system_accent1_600, raw[0]), sys(android.R.color.system_accent2_500, raw[2]),
        )
        okSmoke = status(ok)
        warnSmoke = status(warn)
        errSmoke = status(err)
    }

    internal fun colors(kind: PaletteKind): IntArray = when (kind) {
        PaletteKind.SMOKE -> smoke
        PaletteKind.OK -> okSmoke
        PaletteKind.WARN -> warnSmoke
        PaletteKind.ERR -> errSmoke
    }

    /** Only a hint of the theme's smoke: a question must read as amber all round the screen, not as work. */
    private fun status(c: Int) = intArrayOf(c, mix(c, smoke[0], 0.25f), mix(c, Color.WHITE, 0.25f), mix(c, smoke[2], 0.2f))

    /**
     * Material You accents are often one hue in three tones, and grey wallpapers give colourless ones. Smoke in
     * one hue looks flat, so a colour that sits within [MIN_HUE_GAP] degrees of an earlier one, repeats it, or
     * has almost no saturation is replaced by the first colour turned round the colour wheel (+40, -40, +80
     * degrees): still the phone's own colour family, with a cool and a warm note in it.
     */
    private fun dedupe(c: IntArray): IntArray {
        val out = c.copyOf()
        val hsv = FloatArray(3)
        Color.colorToHSV(out[0], hsv)
        if (hsv[1] < 0.12f) out[0] = if (dark) DUSK_DARK[0] else DUSK_LIGHT[0]
        val base = FloatArray(3)
        Color.colorToHSV(out[0], base)
        val turns = floatArrayOf(40f, -40f, 80f)
        var next = 0
        for (i in 1 until 4) {
            Color.colorToHSV(out[i], hsv)
            val close = (0 until i).any { j -> channelGap(out[i], out[j]) <= 24 || hueGap(out[i], out[j]) < MIN_HUE_GAP }
            if (close || hsv[1] < 0.12f) {
                hsv[0] = (base[0] + turns[next++ % turns.size] + 360f) % 360f
                hsv[1] = maxOf(base[1], 0.45f)
                hsv[2] = if (dark) maxOf(base[2], 0.85f) else base[2]
                out[i] = Color.HSVToColor(hsv)
            }
        }
        return out
    }

    private fun hueGap(a: Int, b: Int): Float {
        val x = FloatArray(3); val y = FloatArray(3)
        Color.colorToHSV(a, x); Color.colorToHSV(b, y)
        val d = abs(x[0] - y[0])
        return minOf(d, 360f - d)
    }

    private fun channelGap(a: Int, b: Int) = maxOf(
        abs(Color.red(a) - Color.red(b)), abs(Color.green(a) - Color.green(b)), abs(Color.blue(a) - Color.blue(b)),
    )

    companion object {
        private const val MIN_HUE_GAP = 28f
        private val DUSK_DARK = intArrayOf(0xFF8E7BFF.toInt(), 0xFFFF79B0.toInt(), 0xFF53D6F0.toInt(), 0xFFFFB86B.toInt())
        private val DUSK_LIGHT = intArrayOf(0xFF5B46E0.toInt(), 0xFFD6408A.toInt(), 0xFF0E9BB8.toInt(), 0xFFD9822B.toInt())

        fun withAlpha(color: Int, alpha: Float): Int =
            (color and 0x00FFFFFF) or ((alpha.coerceIn(0f, 1f) * 255).toInt() shl 24)

        /** [color] with its own alpha multiplied by [alpha]. */
        fun fade(color: Int, alpha: Float): Int = withAlpha(color, Color.alpha(color) / 255f * alpha)

        fun mix(a: Int, b: Int, t: Float): Int {
            val u = t.coerceIn(0f, 1f)
            fun ch(shift: Int) = (((a shr shift) and 0xFF) * (1 - u) + ((b shr shift) and 0xFF) * u).toInt() and 0xFF
            return (ch(24) shl 24) or (ch(16) shl 16) or (ch(8) shl 8) or ch(0)
        }

        /**
         * True when the user turned animations off: on the phone (Settings > Accessibility > Remove animations) or in
         * Parachute's own settings ("Reduce motion", the `reduce_motion` preference of the app's settings store).
         */
        fun reduceMotion(context: Context): Boolean =
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f ||
                context.applicationContext.getSharedPreferences("settings", Context.MODE_PRIVATE).getBoolean("reduce_motion", false)
    }
}
