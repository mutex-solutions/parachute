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
    /** Secondary text (72 %) and meta text (52 %). */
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
            body = sys(android.R.color.system_neutral1_900, 0xFF16161E.toInt())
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
        surface = withAlpha(body, if (dark) 0.92f else 0.94f)
        onSurface2 = withAlpha(onSurface, 0.72f)
        onSurface3 = withAlpha(onSurface, 0.56f)
        hairline = withAlpha(onSurface, if (dark) 0.12f else 0.14f)
        fill = withAlpha(onSurface, 0.09f)
        fillPress = withAlpha(onSurface, 0.22f)
        primary = onSurface
        onPrimary = body
        smoke = dedupe(raw)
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

    private fun status(c: Int) = intArrayOf(c, mix(c, smoke[0], 0.5f), mix(c, Color.WHITE, 0.25f), smoke[2])

    /**
     * Grey wallpapers give near-equal or colourless accents. A colour that repeats an earlier one or has almost no
     * saturation is replaced by the first colour turned round the colour wheel, so the smoke never goes flat.
     */
    private fun dedupe(c: IntArray): IntArray {
        val out = c.copyOf()
        val hsv = FloatArray(3)
        Color.colorToHSV(out[0], hsv)
        if (hsv[1] < 0.12f) out[0] = if (dark) DUSK_DARK[0] else DUSK_LIGHT[0]
        val turns = floatArrayOf(40f, -40f, 80f)
        var next = 0
        for (i in 1 until 4) {
            Color.colorToHSV(out[i], hsv)
            val close = (0 until i).any { j -> channelGap(out[i], out[j]) <= 24 }
            if (close || hsv[1] < 0.12f) {
                Color.colorToHSV(out[0], hsv)
                hsv[0] = (hsv[0] + turns[next++ % turns.size] + 360f) % 360f
                hsv[1] = maxOf(hsv[1], 0.45f)
                out[i] = Color.HSVToColor(hsv)
            }
        }
        return out
    }

    private fun channelGap(a: Int, b: Int) = maxOf(
        abs(Color.red(a) - Color.red(b)), abs(Color.green(a) - Color.green(b)), abs(Color.blue(a) - Color.blue(b)),
    )

    companion object {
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

        /** True when the user turned animations off (Settings > Accessibility > Remove animations). */
        fun reduceMotion(context: Context): Boolean =
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
}
