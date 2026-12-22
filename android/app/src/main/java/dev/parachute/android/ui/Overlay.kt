package dev.parachute.android.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import com.phoneuse.service.OverlayHooks
import com.phoneuse.service.PhoneUseAccessibilityService
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/**
 * Everything Parachute draws over other apps, driven only by [UiBus]: the pill, the screen-edge glow and the tap
 * marks. It lives as long as the accessibility service is bound.
 *
 * All windows are accessibility overlays of the service (no extra permission; the agent's screen reader skips that
 * window type, both when reading and when working out what covers what), and all but one never take touches:
 *  - the **pill window**: a band across the top of the screen, as tall as the pill and its halo need;
 *  - the **glow strips**: four thin windows along the screen edges, only while the agent is in charge ([Aura]);
 *  - the **mark window**: a small window round the place where the agent acts, for under a second;
 *  - the **touch window**: invisible, exactly over the pill's final rectangle. Only here does Parachute take
 *    touches, and it steps aside when the agent itself has to tap under it.
 * Nothing of Parachute lies over the middle of the screen, so apps there get every touch and are composited as
 * without Parachute.
 */
object Overlay : UiBus.StateListener, OverlayHooks, Aura.Host {
    private val main = Handler(Looper.getMainLooper())
    private var service: PhoneUseAccessibilityService? = null
    private var pill: PillView? = null
    private var pillHeight = 0
    private var aura: Aura? = null
    private var marks: TapMarkView? = null
    private val marksBounds = Rect()
    private var touch: TouchView? = null
    private val touchBounds = Rect()
    private var stopTapped = false
    private var spare: View? = null
    private var hiddenForShot = false
    private val shrink = Runnable { sizePill(false) }

    /** Debug builds: draw the Android 11/12 effects on any phone. Takes effect the next time the pill opens. */
    @Volatile var forceFallback = false

    /** Called by the accessibility service when it is bound. */
    fun attach(s: PhoneUseAccessibilityService) {
        main.post {
            service = s
            s.controller.overlay = this
            dev.parachute.android.TaskRunner.wireUi()
            UiBus.removeStateListener(this)
            UiBus.addStateListener(this)
        }
    }

    /** Called by the accessibility service when it goes away. */
    fun detach(s: PhoneUseAccessibilityService) {
        main.post {
            if (service !== s) return@post
            UiBus.removeStateListener(this)
            s.controller.overlay = null
            remove()
            service = null
        }
    }

    override fun onState(state: UiState) {
        when (state) {
            is UiState.Hidden -> pill?.let { p ->
                marks?.release()
                aura?.hide(quick = true)
                removeTouch()
                p.hide { if (UiBus.current is UiState.Hidden) remove() }
            }
            is UiState.ActingAt -> if (pill?.visible == true) mark(state)
            else -> {
                val p = pill ?: add() ?: return
                p.show(state)
                when (state) {
                    is UiState.Working -> { stopTapped = false; if (state.step.isBlank()) aura?.hide(quick = false) else aura?.show(Aura.Mode.WORK) }
                    is UiState.Approval -> aura?.show(Aura.Mode.HOLD)
                    else -> aura?.hide(quick = stopTapped)
                }
                // A question outlines the control it is about until it is answered.
                val t = (state as? UiState.Approval)?.target?.takeIf { it.size == 4 }
                if (t != null) mark(null, Rect(t[0], t[1], t[2], t[3])) else marks?.release()
                placeTouch()
            }
        }
    }

    private fun wm(c: Context) = c.getSystemService(Context.WINDOW_SERVICE) as WindowManager

    private fun params(w: Int, h: Int, touchable: Boolean) = WindowManager.LayoutParams(
        w, h, WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
        WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
            WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS or WindowManager.LayoutParams.FLAG_HARDWARE_ACCELERATED or
            (if (touchable) 0 else WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE),
        PixelFormat.TRANSLUCENT,
    ).apply {
        gravity = Gravity.TOP or Gravity.START
        layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
        setFitInsetsTypes(0)
        windowAnimations = 0
    }

    private fun window(v: View, b: Rect, name: String, touchable: Boolean = false): Boolean {
        val p = params(b.width(), b.height(), touchable).apply { x = b.left; y = b.top; title = name }
        return runCatching { wm(v.context).addView(v, p) }.isSuccess
    }

    private fun move(v: View, b: Rect) {
        val p = v.layoutParams as? WindowManager.LayoutParams ?: return
        if (p.x == b.left && p.y == b.top && p.width == b.width() && p.height == b.height()) return
        p.x = b.left; p.y = b.top; p.width = b.width(); p.height = b.height()
        runCatching { wm(v.context).updateViewLayout(v, p) }
    }

    private fun unwindow(v: View?) { v?.let { runCatching { wm(it.context).removeView(it) } } }

    private fun screen(c: Context): Rect = wm(c).currentWindowMetrics.bounds

    private fun add(): PillView? {
        val s = service ?: return null
        val p = PillView(s)
        p.drift.forceFallback = forceFallback
        pillHeight = (160 * s.resources.displayMetrics.density).toInt()
        if (!window(p, Rect(0, 0, screen(s).width(), pillHeight), "Parachute")) return null
        p.onTargetChanged = { sizePill(true); placeTouch() }
        p.onConfigured = { main.post { aura?.reconfigure(); sizePill(true); placeTouch() } }
        pill = p
        aura = Aura(s, this).also { it.forceFallback = forceFallback }
        return p
    }

    /**
     * Keeps the pill's window just tall enough for the pill and its halo. It grows at once (before the pill
     * springs open) and shrinks only after the pill has settled, so the window never cuts the animation.
     */
    private fun sizePill(growOnly: Boolean) {
        val p = pill ?: return
        val need = p.neededHeight()
        main.removeCallbacks(shrink)
        if (need > pillHeight || (!growOnly && need < pillHeight)) {
            pillHeight = need
            move(p, Rect(0, 0, screen(p.context).width(), need))
        } else if (need < pillHeight) {
            main.postDelayed(shrink, 900)
        }
    }

    private fun remove() {
        main.removeCallbacks(shrink)
        removeTouch()
        aura?.remove(); aura = null
        unwindow(marks); marks = null
        unwindow(spare); spare = null
        unwindow(pill); pill = null
    }

    private fun removeTouch() {
        unwindow(touch)
        touch = null
        touchBounds.setEmpty()
    }

    /** Puts the touch window exactly over the pill's final rectangle. */
    private fun placeTouch() {
        val p = pill ?: return
        val b = p.targetBounds()
        if (b.isEmpty || !p.visible) return
        touchBounds.set(b)
        val existing = touch
        if (existing == null) {
            val v = TouchView(p.context, p)
            if (window(v, b, "Parachute pill", touchable = true)) touch = v
        } else {
            existing.offX = 0; existing.offY = 0
            move(existing, b)
        }
        touch?.contentDescription = p.describe()
    }

    private fun setTouchable(on: Boolean) {
        val v = touch ?: return
        val p = v.layoutParams as WindowManager.LayoutParams
        p.flags = if (on) p.flags and WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE.inv() else p.flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        runCatching { wm(v.context).updateViewLayout(v, p) }
    }

    /** Shows a tap mark: the mark window is put round all live marks and goes when the last one has faded. */
    private fun mark(at: UiState.ActingAt?, hold: Rect? = null) {
        val s = service ?: return
        val existing = marks
        val v = existing ?: TapMarkView(s).also { m -> m.onIdle = { main.post { if (marks === m) { unwindow(m); marks = null } } } }
        at?.let { v.mark(it.left, it.top, it.right, it.bottom) }
        hold?.let { v.hold(it.left, it.top, it.right, it.bottom) }
        val b = Rect()
        for (r in v.live()) b.union(r.left.toInt() - v.reach, r.top.toInt() - v.reach, r.right.toInt() + v.reach, r.bottom.toInt() + v.reach)
        if (!b.intersect(screen(s))) return
        v.originX = b.left; v.originY = b.top
        if (existing == null) {
            if (window(v, b, "Parachute mark")) marks = v
        } else {
            move(v, b)
        }
        marksBounds.set(b)
    }

    override fun addStrip(view: View, bounds: Rect): Boolean = window(view, bounds, "Parachute glow")

    override fun removeStrip(view: View) = unwindow(view)

    // ---- hooks of the device controller: the overlay never gets in the agent's way

    /** A gesture of the agent that starts under the pill goes through it: the touch window steps aside for it. */
    override suspend fun <T> passThrough(starts: List<Pair<Int, Int>>, block: suspend () -> T): T {
        val under = withContext(Dispatchers.Main.immediate) {
            val hit = touch != null && starts.any { (x, y) -> touchBounds.contains(x, y) }
            if (hit) {
                // The pill steps back and lets the touch through; Stop stays solid and live unless the tap is under it.
                pill?.ghost = true
                val stop = pill?.stopBounds()
                val v = touch
                if (stop != null && v != null && starts.none { (x, y) -> stop.contains(x, y) }) {
                    v.offX = stop.left - touchBounds.left; v.offY = stop.top - touchBounds.top
                    move(v, stop)
                } else {
                    // The tap is under Stop itself: Stop is never given up, it moves to the bottom for this gesture.
                    // The pill's own Stop is switched off only once the spare one is up. If it cannot be shown the pill
                    // stays as it is and the agent's tap lands on Stop, which stops the task: the safe side.
                    if (stop == null) setTouchable(false)
                    else if (spareStop(starts)) { setTouchable(false); pill?.stopAway = true }
                }
            }
            hit
        }
        if (!under) return block()
        try {
            delay(60)
            return block()
        } finally {
            withContext(NonCancellable + Dispatchers.Main.immediate) {
                pill?.ghost = false
                pill?.stopAway = false
                unwindow(spare); spare = null
                touch?.let { it.offX = 0; it.offY = 0; if (!touchBounds.isEmpty) move(it, touchBounds) }
                setTouchable(true)
            }
        }
    }

    /** A Stop button 16 dp above the bottom inset (or at the top when the gesture also touches that place). */
    private fun spareStop(starts: List<Pair<Int, Int>>): Boolean {
        val s = service ?: return false
        val d = s.resources.displayMetrics.density
        val size = (56 * d).toInt()
        val m = wm(s).currentWindowMetrics
        val inset = m.windowInsets.getInsetsIgnoringVisibility(android.view.WindowInsets.Type.systemBars() or android.view.WindowInsets.Type.displayCutout())
        val sc = m.bounds
        val left = sc.centerX() - size / 2
        var b = Rect(left, sc.bottom - inset.bottom - (16 * d).toInt() - size, left + size, sc.bottom - inset.bottom - (16 * d).toInt())
        if (starts.any { (x, y) -> b.contains(x, y) }) b = Rect(left, sc.centerY() - size / 2, left + size, sc.centerY() + size / 2)
        val v = SpareStop(s)
        if (!window(v, b, "Parachute stop", touchable = true)) return false
        spare = v
        return true
    }

    /** Screenshots taken for the agent do not show the overlay. */
    override suspend fun <T> hiddenForCapture(block: suspend () -> T): T {
        val shown = withContext(Dispatchers.Main.immediate) { pill != null && setShown(false) }
        if (!shown) return block()
        try {
            delay(50)
            return block()
        } finally {
            withContext(NonCancellable + Dispatchers.Main.immediate) { setShown(true) }
        }
    }

    private fun setShown(on: Boolean): Boolean {
        hiddenForShot = !on
        val a = if (on) 1f else 0f
        pill?.alpha = a
        marks?.alpha = a
        spare?.alpha = a
        aura?.setAlpha(a)
        return true
    }

    /** The overlay never takes input focus (FLAG_NOT_FOCUSABLE), so there is nothing to release. */
    override suspend fun releaseInputFocus() = Unit

    /** The invisible window over the pill: turns taps into [UiAction]s. A long press opens Settings. */
    @SuppressLint("ViewConstructor")
    private class TouchView(context: Context, private val pill: PillView) : View(context) {
        private var down: PillView.Hit? = null
        /** Where this window is inside the pill's rectangle (not zero while only Stop takes touches). */
        var offX = 0; var offY = 0
        private var downY = 0f
        private var swiped = false
        /** True while the finger went down on the pill's body, not on a button: only there a long press means Settings. */
        private var onBody = false
        private val longPress = Runnable {
            if (onBody && !swiped) {
                onBody = false
                performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                UiBus.act(UiAction.OpenSettings)
            }
        }

        init { contentDescription = "Parachute" }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downY = e.y
                    swiped = false
                    val at = pill.hitAt(e.x + offX, e.y + offY)
                    onBody = (at == null || at.action is UiAction.TapToTalk) && offX == 0 && offY == 0
                    down = at?.takeIf { pill.accepts(it) }
                    pill.setPressed(down?.id ?: -1)
                    removeCallbacks(longPress)
                    postDelayed(longPress, 550)
                }
                MotionEvent.ACTION_MOVE -> {
                    if (!swiped && downY - e.y > 20 * resources.displayMetrics.density) {
                        // A swipe up puts the pill away.
                        swiped = true
                        cancel()
                        UiBus.act(UiAction.Dismiss)
                    } else if (down != null && pill.hitAt(e.x + offX, e.y + offY)?.id != down?.id) {
                        cancel()
                    }
                }
                MotionEvent.ACTION_UP -> {
                    val hit = down
                    cancel()
                    if (hit != null) {
                        performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                        if (hit.action is UiAction.Stop) stopTapped = true
                        if (hit.action is UiAction.Answer || hit.action is UiAction.PlanAnswer) {
                            // The answer button stays pressed for a moment, so the tap is seen before the card folds.
                            pill.setPressed(hit.id)
                            postDelayed({ pill.setPressed(-1); UiBus.act(hit.action) }, 100)
                        } else {
                            UiBus.act(hit.action)
                        }
                    }
                }
                MotionEvent.ACTION_CANCEL -> cancel()
            }
            return true
        }

        private fun cancel() {
            removeCallbacks(longPress)
            onBody = false
            down = null
            pill.setPressed(-1)
        }
    }

    /** Stop on its own, shown only while the agent taps under the pill's Stop. Same red, same square, same action. */
    private class SpareStop(context: Context) : View(context) {
        private val paint = android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG)
        private val box = android.graphics.RectF()

        init { contentDescription = "Stop" }

        override fun onDraw(canvas: android.graphics.Canvas) {
            val d = resources.displayMetrics.density
            val cx = width / 2f; val cy = height / 2f
            val night = resources.configuration.uiMode and android.content.res.Configuration.UI_MODE_NIGHT_MASK == android.content.res.Configuration.UI_MODE_NIGHT_YES
            paint.color = if (night) 0xFFDF405B.toInt() else 0xFFD3304D.toInt()
            canvas.drawCircle(cx, cy, 24 * d, paint)
            paint.color = android.graphics.Color.WHITE
            box.set(cx - 6.5f * d, cy - 6.5f * d, cx + 6.5f * d, cy + 6.5f * d)
            canvas.drawRoundRect(box, 3 * d, 3 * d, paint)
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            if (e.actionMasked == MotionEvent.ACTION_DOWN) {
                performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                stopTapped = true
                UiBus.act(UiAction.Stop)
            }
            return true
        }
    }
}
