package dev.parachute.android.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowManager
import com.phoneuse.service.OverlayHooks
import com.phoneuse.service.PhoneUseAccessibilityService
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/**
 * Everything Parachute draws over other apps, driven only by [UiBus]: the pill, the screen-edge glow and the tap
 * marks. It lives as long as the accessibility service is bound.
 *
 * Two accessibility-overlay windows (no extra permission; the agent's screen reader skips that window type, both
 * when reading and when working out what covers what):
 *  - the **stage**: the whole screen, never touchable, so every touch goes to the app underneath. Pill, glow and
 *    marks are drawn here and can move freely without resizing a window;
 *  - the **touch window**: invisible, exactly over the pill's final rectangle. Only here does Parachute take
 *    touches, and it steps aside when the agent itself has to tap under it.
 */
object Overlay : UiBus.StateListener, OverlayHooks {
    private val main = Handler(Looper.getMainLooper())
    private var service: PhoneUseAccessibilityService? = null
    private var stage: Stage? = null
    private var touch: TouchView? = null
    private val touchBounds = Rect()
    private var stopTapped = false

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
            is UiState.Hidden -> stage?.let { st ->
                st.glow.hide(quick = true)
                removeTouch()
                st.pill.hide { if (UiBus.current is UiState.Hidden) remove() }
            }
            is UiState.ActingAt -> stage?.takeIf { it.pill.visible }?.marks?.mark(state.left, state.top, state.right, state.bottom)
            else -> {
                val st = stage ?: add() ?: return
                st.pill.show(state)
                when (state) {
                    is UiState.Working -> { stopTapped = false; st.glow.show(EdgeGlowView.Mode.WORK) }
                    is UiState.Approval -> st.glow.show(EdgeGlowView.Mode.HOLD)
                    else -> st.glow.hide(quick = stopTapped)
                }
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
    }

    private fun add(): Stage? {
        val s = service ?: return null
        val st = Stage(s)
        st.glow.forceFallback = forceFallback
        st.pill.drift.forceFallback = forceFallback
        val p = params(WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT, false).apply { title = "Parachute" }
        if (runCatching { wm(s).addView(st, p) }.isFailure) return null
        st.pill.onTargetChanged = { placeTouch() }
        stage = st
        return st
    }

    private fun remove() {
        removeTouch()
        stage?.let { v -> runCatching { wm(v.context).removeView(v) } }
        stage = null
    }

    private fun removeTouch() {
        touch?.let { v -> runCatching { wm(v.context).removeView(v) } }
        touch = null
        touchBounds.setEmpty()
    }

    /** Puts the touch window exactly over the pill's final rectangle. */
    private fun placeTouch() {
        val st = stage ?: return
        val s = service ?: return
        val b = st.pill.targetBounds()
        if (b.isEmpty || !st.pill.visible) return
        touchBounds.set(b)
        val existing = touch
        if (existing == null) {
            val v = TouchView(s, st.pill)
            val p = params(b.width(), b.height(), true).apply { x = b.left; y = b.top; title = "Parachute pill" }
            if (runCatching { wm(s).addView(v, p) }.isSuccess) touch = v
        } else {
            val p = existing.layoutParams as WindowManager.LayoutParams
            if (p.x != b.left || p.y != b.top || p.width != b.width() || p.height != b.height()) {
                p.x = b.left; p.y = b.top; p.width = b.width(); p.height = b.height()
                runCatching { wm(s).updateViewLayout(existing, p) }
            }
        }
    }

    private fun setTouchable(on: Boolean) {
        val v = touch ?: return
        val p = v.layoutParams as WindowManager.LayoutParams
        p.flags = if (on) p.flags and WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE.inv() else p.flags or WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        runCatching { wm(v.context).updateViewLayout(v, p) }
    }

    // ---- hooks of the device controller: the overlay never gets in the agent's way

    /** A gesture of the agent that starts under the pill goes through it: the touch window steps aside for it. */
    override suspend fun <T> passThrough(starts: List<Pair<Int, Int>>, block: suspend () -> T): T {
        val under = withContext(Dispatchers.Main.immediate) {
            val hit = touch != null && starts.any { (x, y) -> touchBounds.contains(x, y) }
            if (hit) setTouchable(false)
            hit
        }
        if (!under) return block()
        delay(60)
        try {
            return block()
        } finally {
            withContext(Dispatchers.Main.immediate) { setTouchable(true) }
        }
    }

    /** Screenshots taken for the agent do not show the overlay. */
    override suspend fun <T> hiddenForCapture(block: suspend () -> T): T {
        val shown = withContext(Dispatchers.Main.immediate) { stage?.also { it.alpha = 0f } != null }
        if (!shown) return block()
        delay(50)
        try {
            return block()
        } finally {
            withContext(Dispatchers.Main.immediate) { stage?.alpha = 1f }
        }
    }

    /** The overlay never takes input focus (FLAG_NOT_FOCUSABLE), so there is nothing to release. */
    override suspend fun releaseInputFocus() = Unit

    /** The full-screen window's content: glow at the bottom, tap marks, the pill on top. */
    private class Stage(context: Context) : ViewGroup(context) {
        val glow = EdgeGlowView(context)
        val marks = TapMarkView(context)
        val pill = PillView(context)
        private var night = context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK

        init {
            addView(glow); addView(marks); addView(pill)
            importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        }

        override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
            setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), MeasureSpec.getSize(heightMeasureSpec))

        override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
            glow.place(r - l, b - t)
            marks.layout(0, 0, r - l, b - t)
            pill.layout(0, 0, r - l, b - t)
        }

        override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
            val bars = insets.getInsetsIgnoringVisibility(WindowInsets.Type.statusBars()).top
            val cutout = insets.displayCutout?.safeInsetTop ?: 0
            pill.setTopInset(maxOf(bars, cutout))
            return insets
        }

        override fun onConfigurationChanged(newConfig: Configuration) {
            super.onConfigurationChanged(newConfig)
            night = newConfig.uiMode and Configuration.UI_MODE_NIGHT_MASK
            // Dark/light or a new wallpaper palette: take the colours again.
            glow.reloadPalette(); marks.reloadPalette(); pill.reloadPalette()
            requestLayout()
        }
    }

    /** The invisible window over the pill: turns taps into [UiAction]s. A long press opens Settings. */
    @SuppressLint("ViewConstructor")
    private class TouchView(context: Context, private val pill: PillView) : View(context) {
        private var down: PillView.Hit? = null
        private val longPress = Runnable {
            if (down != null) {
                down = null
                pill.setPressed(-1)
                performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                UiBus.act(UiAction.OpenSettings)
            }
        }

        init { contentDescription = "Parachute" }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    down = pill.hitAt(e.x, e.y)
                    pill.setPressed(down?.id ?: -1)
                    removeCallbacks(longPress)
                    postDelayed(longPress, 550)
                }
                MotionEvent.ACTION_MOVE -> if (down != null && pill.hitAt(e.x, e.y)?.id != down?.id) cancel()
                MotionEvent.ACTION_UP -> {
                    val hit = down
                    cancel()
                    if (hit != null) {
                        performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                        if (hit.action is UiAction.Stop) stopTapped = true
                        UiBus.act(hit.action)
                    }
                }
                MotionEvent.ACTION_CANCEL -> cancel()
            }
            return true
        }

        private fun cancel() {
            removeCallbacks(longPress)
            down = null
            pill.setPressed(-1)
        }
    }
}
