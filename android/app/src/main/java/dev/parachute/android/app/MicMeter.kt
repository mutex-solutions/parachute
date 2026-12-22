package dev.parachute.android.app

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.Canvas
import android.graphics.Paint
import android.view.View
import dev.parachute.android.R
import dev.parachute.android.voice.Capture
import dev.parachute.android.voice.MicSource
import kotlin.concurrent.thread
import kotlin.math.log10
import kotlin.math.sqrt

/**
 * A live microphone level meter for Settings: tap it and it listens for eight seconds, then says whether it heard you, showing the level as a bar
 * (the same -52..-16 dB scale that drives the pill's smoke, tokens.md §4.7). Nothing is recorded or sent.
 */
class MicMeter(context: Context) : View(context) {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val d = resources.displayMetrics.density
    // Strong enough to be seen at rest: an empty meter still has to look like a meter.
    private val track = Kit.alpha(context.getColor(R.color.on_surface_variant), 0.28f)
    private val ok = context.getColor(R.color.ok)
    private val warn = context.getColor(R.color.warn)
    private val ink = context.getColor(R.color.on_surface_variant)
    @Volatile private var running = false
    @Volatile private var level = 0f
    private var shown = 0f
    private var note = "Tap to test"

    init {
        isClickable = true
        contentDescription = "Microphone test"
        accessibilityLiveRegion = ACCESSIBILITY_LIVE_REGION_POLITE
        setOnClickListener { start() }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
        setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), (48 * d).toInt())

    private fun start() {
        if (running) return
        if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            dev.parachute.android.PermissionActivity.show(context, dev.parachute.android.PermissionActivity.MICROPHONE)
            return
        }
        running = true
        say("Say something…")
        var loudest = 0f
        thread(name = "parachute-meter") {
            try {
                MicSource().use { mic ->
                    val frame = ShortArray(Capture.FRAME_SAMPLES)
                    val end = System.currentTimeMillis() + 8_000
                    while (running && System.currentTimeMillis() < end) {
                        val n = mic.read(frame)
                        if (n <= 0) break
                        var sum = 0.0
                        for (i in 0 until n) { val v = frame[i] / 32768.0; sum += v * v }
                        val db = 20 * log10(sqrt(sum / n) + 1e-7)
                        level = ((db + 52) / 36).toFloat().coerceIn(0f, 1f)
                        loudest = maxOf(loudest, level)
                    }
                }
                val heard = loudest > 0.25f
                post { say(if (heard) "It hears you · tap to test again" else "It heard nothing. Speak louder, or tap to test again") }
            } catch (e: Exception) {
                post { say("Another app is using the microphone. Close it and tap again") }
            }
            running = false
            level = 0f
            postInvalidate()
        }
        invalidate()
    }

    /** Shows [text] under the bar, and to TalkBack as the view's state. */
    private fun say(text: String) {
        note = text
        stateDescription = text
        invalidate()
    }

    override fun onDetachedFromWindow() {
        running = false
        super.onDetachedFromWindow()
    }

    override fun onDraw(canvas: Canvas) {
        val w = width.toFloat()
        val barH = 10 * d
        shown += (level - shown) * 0.35f
        // 24 segments, green turning amber at the loud end: a meter, visibly not a slider.
        val gap = 3 * d
        val seg = (w - gap * 23) / 24
        val lit = (shown * 24 + 0.5f).toInt()
        for (i in 0 until 24) {
            paint.color = if (i >= lit) track else if (i < 18) ok else warn
            val x = i * (seg + gap)
            canvas.drawRoundRect(x, 0f, x + seg, barH, 2 * d, 2 * d, paint)
        }
        paint.color = ink
        paint.textSize = 14 * resources.displayMetrics.scaledDensity
        canvas.drawText(note, 0f, barH + 22 * d, paint)
        if (running || shown > 0.01f) postInvalidateOnAnimation()
    }
}
