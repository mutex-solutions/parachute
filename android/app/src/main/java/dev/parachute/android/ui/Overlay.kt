package dev.parachute.android.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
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
 *  - the **touch windows**: invisible, one over each control of the pill (the mark, Stop or Close, each answer
 *    button). Only here does Parachute take touches; a touch on the pill's text goes to the app under it. A control
 *    steps aside when the agent itself has to tap under it (Stop moves to the bottom instead of going away).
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
    /** The touch windows, one per control of the pill; the pill's text takes no touches. */
    private val touches = ArrayList<TouchView>()
    /** The pill's final rectangle on the screen. */
    private val touchBounds = Rect()
    /** How far the pill sits below its usual place, so a question does not cover the control it is about. */
    private var drop = 0
    private var dropNow = 0
    private var dropAnim: android.animation.ValueAnimator? = null
    private var stopTapped = false
    private var spare: View? = null
    private var hiddenForShot = false
    private val shrink = Runnable { sizePill(false) }

    /**
     * True while the screen is off or locked: nothing of Parachute shows on the lock screen and nothing there takes
     * touches. A question asked meanwhile cannot be answered and runs out, which means no.
     */
    private var locked = false
    private val lockWatch = object : android.content.BroadcastReceiver() {
        override fun onReceive(c: Context, i: android.content.Intent) {
            val km = c.getSystemService(Context.KEYGUARD_SERVICE) as? android.app.KeyguardManager
            locked = i.action == android.content.Intent.ACTION_SCREEN_OFF || km?.isKeyguardLocked == true
            applyLock()
        }
    }

    /** True while the notification shade (or another large window of the system UI) covers the screen. */
    private var shade = false

    /**
     * Whether Parachute keeps off the screen now: always on the lock screen; over the shade unless a task is running
     * (then Stop, and a question about what the agent does there, must stay within reach).
     */
    private val away: Boolean
        get() = locked || (shade && UiBus.current.let { it !is UiState.Working && it !is UiState.Approval })

    /**
     * Called by the accessibility service when the set of windows changed: when a large window of the system UI is
     * up (the notification shade, quick settings), the waiting pill gets out of its way, so no button of the pill
     * lies over a quick-settings tile.
     */
    fun onWindows(s: PhoneUseAccessibilityService, ws: List<android.view.accessibility.AccessibilityWindowInfo>) {
        val up = shadeIn(s, ws)
        // A shade that is on its way out (see [shadeWatch]) does not count as up again.
        main.post { if (up != shade && SystemClock.uptimeMillis() >= (if (up) leftUntil else hintUntil)) { shade = up; applyLock() } }
    }

    /**
     * While a task runs, the windows are also looked at twenty times a second: the system reports a change of windows
     * late (up to a second), and for that long the card would lie over the shade, or Stop alone over the app.
     */
    private val shadeWatch = object : Runnable {
        override fun run() {
            val s = service ?: return
            if (pill == null || UiBus.current.let { it !is UiState.Working && it !is UiState.Approval }) { watching = false; return }
            val now = SystemClock.uptimeMillis()
            val listed = shadeIn(s, runCatching { s.windows }.getOrDefault(emptyList()))
            // The window list keeps the shade for half a second after it began to close. The active window tells it
            // earlier: it is the shade's while the shade is open, and the app's again as soon as the shade starts to go.
            val active = if (listed) runCatching { s.rootInActiveWindow?.packageName?.toString() }.getOrNull() else null
            if (!listed) shadeActive = false
            else if (active == SYSTEM_UI) { if (now >= leftUntil) shadeActive = true }
            else if (shadeActive && active != null) { shadeActive = false; leftUntil = now + LEFT_MS }
            val up = (listed && now >= leftUntil) || now < hintUntil
            if (up != shade) { shade = up; applyLock() }
            main.postDelayed(this, 50)
        }
    }
    private var watching = false
    private var shadeActive = false
    /** Until then (uptime ms) a shade still in the window list does not count: it was seen leaving. */
    private var leftUntil = 0L
    private const val SYSTEM_UI = "com.android.systemui"
    private const val LEFT_MS = 1200L

    /** Until then (uptime ms) the shade counts as open on the word of [onSystemPane], before the window list says so. */
    private var hintUntil = 0L

    /**
     * Called by the accessibility service when a pane of the system UI has just appeared. While a task runs, the card
     * steps back at once; if no large system window follows within [HINT_MS] (it was the volume panel, say), it returns.
     */
    fun onSystemPane() {
        main.post {
            if (pill == null || UiBus.current.let { it !is UiState.Working && it !is UiState.Approval }) return@post
            hintUntil = SystemClock.uptimeMillis() + HINT_MS
            leftUntil = 0L
            if (!watching) { watching = true; main.postDelayed(shadeWatch, 50) }
            if (!shade) { shade = true; applyLock() }
        }
    }
    private const val HINT_MS = 500L

    private fun shadeIn(s: PhoneUseAccessibilityService, ws: List<android.view.accessibility.AccessibilityWindowInfo>): Boolean {
        val screen = s.resources.displayMetrics.heightPixels
        val r = Rect()
        return runCatching {
            ws.any { w ->
                w.type == android.view.accessibility.AccessibilityWindowInfo.TYPE_SYSTEM &&
                    run { w.getBoundsInScreen(r); r.height() > screen / 2 } && w.root?.packageName?.toString() == "com.android.systemui"
            }
        }.getOrDefault(false)
    }

    /**
     * Whether an answer may be taken right now: asked of the system at the moment of the tap, not from the last
     * window event, so a button that is still on screen while the shade comes down cannot say yes.
     */
    private fun answerable(): Boolean {
        if (away || stopOnly || hiddenForShot) return false
        val s = service ?: return false
        return !shadeIn(s, runCatching { s.windows }.getOrDefault(emptyList()))
    }

    /** True while a task runs under the open shade: then only Stop shows and takes touches, no card, glow or marks. */
    private val stopOnly: Boolean
        get() = !locked && shade && UiBus.current.let { it is UiState.Working || it is UiState.Approval }
    private var wasStopOnly = false

    private fun applyLock() {
        if (hiddenForShot) return
        val only = stopOnly
        setShown(!away)
        hiddenForShot = false
        // The shade came back while Stop was still travelling home: start again from "only Stop".
        if (only) back?.let { running -> back = null; running.cancel(); unwindow(spare); spare = null }
        if (back == null) pill?.bare = only
        if (only) { marks?.alpha = 0f; aura?.setAlpha(0f) }
        // Under the shade Stop leaves the pill's place (it would lie on a quick-settings tile) for the free strip at
        // the bottom of the screen. Only if it cannot be shown there does the pill's own Stop stay.
        val moved = only && (spare != null || spareStop(emptyList()))
        // The shade is gone: the card fades back and Stop travels from the bottom to its place on the card in the same
        // 220 ms, so there is never a moment with Stop alone on the screen.
        if (!only && wasStopOnly) { comeBack(); wasStopOnly = false; touches.forEach { setTouchable(it, !away) }; pill?.rearm(); return }
        if (back != null) return
        // A window needs a few frames to appear: the pill's own Stop goes only once the spare one is on the screen,
        // so Stop is never missing (two for a moment is right, none is not).
        if (moved && !wasStopOnly) { pill?.stopAway = false; main.postDelayed({ if (stopOnly && spare != null && back == null) pill?.stopAway = true }, 250) }
        else pill?.stopAway = moved
        val stop = pill?.stopBounds()?.apply { offset(0, drop) }
        touches.forEach { setTouchable(it, !away && (!only || (!moved && stop != null && Rect.intersects(it.home, stop)))) }
        // Back from under the shade, an answer button is live only after a moment, like a card that just appeared.
        if (wasStopOnly && !only) pill?.rearm()
        wasStopOnly = only
    }

    private var back: android.animation.ValueAnimator? = null

    /** The way back from "only Stop": see [applyLock]. Stop can be tapped the whole time (the spare one, then the card's). */
    private fun comeBack() {
        val p = pill
        val sp = spare
        val to = p?.stopBounds()?.apply { offset(0, drop) }
        val from = (sp?.layoutParams as? WindowManager.LayoutParams)?.let { Rect(it.x, it.y, it.x + it.width, it.y + it.height) }
        back?.cancel()
        if (p == null || sp == null || to == null || from == null || Palette.reduceMotion(p.context)) {
            unwindow(sp); spare = null
            p?.bareAmount = 0f; p?.stopAway = false
            return
        }
        p.stopAway = true
        back = android.animation.ValueAnimator.ofFloat(0f, 1f).apply {
            duration = 180
            interpolator = android.view.animation.DecelerateInterpolator(1.8f)
            addUpdateListener { a ->
                val t = a.animatedValue as Float
                p.bareAmount = 1f - t
                val x = from.left + ((to.centerX() - from.width() / 2 - from.left) * t).toInt()
                val y = from.top + ((to.centerY() - from.height() / 2 - from.top) * t).toInt()
                move(sp, Rect(x, y, x + from.width(), y + from.height()))
            }
            addListener(object : android.animation.AnimatorListenerAdapter() {
                override fun onAnimationEnd(animation: android.animation.Animator) {
                    if (back !== animation) return
                    back = null
                    if (spare === sp) { unwindow(sp); spare = null }
                    p.bareAmount = 0f
                    p.stopAway = false
                }
            })
            start()
        }
    }

    /** Debug builds: draw the Android 11/12 effects on any phone. Takes effect the next time the pill opens. */
    @Volatile var forceFallback = false

    /** Called by the accessibility service when it is bound. */
    fun attach(s: PhoneUseAccessibilityService) {
        main.post {
            service = s
            s.controller.overlay = this
            runCatching {
                s.registerReceiver(lockWatch, android.content.IntentFilter().apply {
                    addAction(android.content.Intent.ACTION_SCREEN_OFF); addAction(android.content.Intent.ACTION_SCREEN_ON); addAction(android.content.Intent.ACTION_USER_PRESENT)
                })
            }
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
            runCatching { s.unregisterReceiver(lockWatch) }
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
                    is UiState.Working -> { stopTapped = false; if (!watching) { watching = true; main.postDelayed(shadeWatch, 50) }; if (state.step.isBlank()) aura?.hide(quick = false) else aura?.show(Aura.Mode.WORK) }
                    is UiState.Approval -> { aura?.show(Aura.Mode.HOLD); if (!watching) { watching = true; main.postDelayed(shadeWatch, 50) } }
                    else -> aura?.hide(quick = stopTapped)
                }
                // A question outlines the control it is about until it is answered.
                val t = (state as? UiState.Approval)?.target?.takeIf { it.size == 4 }
                if (t != null) mark(null, Rect(t[0], t[1], t[2], t[3])) else marks?.release()
                setDrop(if (t != null) clearOf(p, Rect(t[0], t[1], t[2], t[3])) else 0)
                placeTouch()
                if (locked || shade) applyLock()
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
            move(p, Rect(0, dropNow, screen(p.context).width(), dropNow + need))
        } else if (need < pillHeight) {
            main.postDelayed(shrink, 900)
        }
    }

    /**
     * How far down the pill has to sit so that its card does not cover [target], the control a question is about
     * (and with it the row that names the thing): just under the control. Zero when the card is clear of it anyway.
     */
    private fun clearOf(p: PillView, target: Rect): Int {
        val d = p.resources.displayMetrics.density
        val card = p.targetBounds()
        val keep = Rect(target).apply { inset((-12 * d).toInt(), (-12 * d).toInt()) }
        if (card.isEmpty || !Rect.intersects(card, keep)) return 0
        val down = keep.bottom + (12 * d).toInt() - card.top
        return if (card.bottom + down <= screen(p.context).bottom - (64 * d).toInt()) down else 0
    }

    /** Slides the pill's window to [to] pixels below its usual place. The touch windows go to the final place at once. */
    private fun setDrop(to: Int) {
        if (to == drop) return
        drop = to
        dropAnim?.cancel()
        val p = pill ?: return
        if (Palette.reduceMotion(p.context)) { dropNow = to; move(p, Rect(0, to, screen(p.context).width(), to + pillHeight)); return }
        dropAnim = android.animation.ValueAnimator.ofInt(dropNow, to).apply {
            duration = 260
            interpolator = android.view.animation.DecelerateInterpolator(1.8f)
            addUpdateListener { a ->
                dropNow = a.animatedValue as Int
                pill?.let { move(it, Rect(0, dropNow, screen(it.context).width(), dropNow + pillHeight)) }
            }
            start()
        }
    }

    private fun remove() {
        main.removeCallbacks(shrink)
        dropAnim?.cancel(); dropAnim = null; drop = 0; dropNow = 0
        removeTouch()
        aura?.remove(); aura = null
        unwindow(marks); marks = null
        unwindow(spare); spare = null
        unwindow(pill); pill = null
    }

    private fun removeTouch() {
        touches.forEach { unwindow(it) }
        touches.clear()
        touchBounds.setEmpty()
    }

    /**
     * Puts one touch window over each control of the pill: the mark at the left (tap to talk, hold for Settings,
     * swipe up to close), the round control at the right, and each answer button. The text between them takes no
     * touches, so a tap there reaches the app underneath. Each window has its own name for a screen reader.
     */
    private fun placeTouch() {
        val p = pill ?: return
        val b = p.targetBounds()
        if (b.isEmpty || !p.visible) return
        b.offset(0, drop)
        touchBounds.set(b)
        val zones = p.touchZones()
        while (touches.size > zones.size) unwindow(touches.removeAt(touches.size - 1))
        zones.forEachIndexed { i, z ->
            val r = Rect(b.left + z.rect.left, b.top + z.rect.top, b.left + z.rect.right, b.top + z.rect.bottom)
            val v = touches.getOrNull(i) ?: TouchView(p.context, p).also { n -> if (window(n, r, "Parachute pill", touchable = true)) touches.add(n) else return@forEachIndexed }
            v.offX = z.rect.left; v.offY = z.rect.top
            v.body = z.body
            v.scroll = z.scroll
            v.action = z.action
            v.home.set(r)
            v.contentDescription = z.label
            move(v, r)
        }
    }

    private fun setTouchable(v: TouchView, on: Boolean) {
        val p = v.layoutParams as? WindowManager.LayoutParams ?: return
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
            val hit = touches.isNotEmpty() && starts.any { (x, y) -> touchBounds.contains(x, y) }
            if (hit) {
                // The pill steps back so the app shows through; only a control right over the tap is switched off.
                pill?.ghost = true
                val stop = pill?.stopBounds()?.apply { offset(0, drop) }
                for (v in touches) {
                    if (starts.none { (x, y) -> v.home.contains(x, y) }) continue
                    // The tap is under Stop itself: Stop is never given up, it moves to the bottom for this gesture.
                    // The pill's own Stop is switched off only once the spare one is up. If it cannot be shown the pill
                    // stays as it is and the agent's tap lands on Stop, which stops the task: the safe side.
                    if (stop != null && Rect.intersects(v.home, stop)) { if (spareStop(starts)) { setTouchable(v, false); pill?.stopAway = true } }
                    else setTouchable(v, false)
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
                touches.forEach { setTouchable(it, true) }
                if (locked || shade) applyLock()
            }
        }
    }

    /** A Stop button 16 dp above the bottom inset (or at the top when the gesture also touches that place). */
    private fun spareStop(starts: List<Pair<Int, Int>>): Boolean {
        val s = service ?: return false
        spare?.let { unwindow(it); spare = null }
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
            withContext(NonCancellable + Dispatchers.Main.immediate) { setShown(true); hiddenForShot = false; if (locked || shade) applyLock() }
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
        /** Where this window is inside the pill's rectangle. */
        var offX = 0; var offY = 0
        /** Where this window is on the screen. */
        val home = Rect()
        /** True for the window over the pill's mark: only there a long press opens Settings. */
        var body = false
        /** True for the window over the text of a long question: a drag scrolls it. */
        var scroll = false
        private var lastY = 0f
        private var speed: android.view.VelocityTracker? = null
        /** What a screen reader's double tap does here. */
        var action: UiAction? = null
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

        init { contentDescription = "Parachute"; isClickable = true }

        override fun performClick(): Boolean {
            super.performClick()
            if (scroll) { pill.pageBody(); return true }
            action?.let {
                if ((it is UiAction.Answer || it is UiAction.PlanAnswer) && (!answerable() || !pill.accepts(it))) return true
                if (it is UiAction.Stop) stopTapped = true
                UiBus.act(it)
            }
            return true
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(e: MotionEvent): Boolean {
            if (scroll) { drag(e); return true }
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downY = e.y
                    swiped = false
                    val at = pill.hitAt(e.x + offX, e.y + offY)
                    onBody = body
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
                            // An answer counts only if the card is really in front, at the tap and when it is sent.
                            if (!answerable()) return true
                            // The answer button stays pressed for a moment, so the tap is seen before the card folds.
                            pill.setPressed(hit.id)
                            postDelayed({ pill.setPressed(-1); if (answerable()) UiBus.act(hit.action) }, 100)
                        } else {
                            UiBus.act(hit.action)
                        }
                    }
                }
                MotionEvent.ACTION_CANCEL -> cancel()
            }
            return true
        }

        /** Scrolls a long question with the finger; its countdown stands still while the finger is down. */
        private fun drag(e: MotionEvent) {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> { lastY = e.y; pill.reading(true); speed?.recycle(); speed = android.view.VelocityTracker.obtain() }
                MotionEvent.ACTION_MOVE -> { pill.scrollBody(lastY - e.y); lastY = e.y }
            }
            speed?.addMovement(e)
            if (e.actionMasked == MotionEvent.ACTION_UP || e.actionMasked == MotionEvent.ACTION_CANCEL) {
                speed?.let { it.computeCurrentVelocity(1000); if (e.actionMasked == MotionEvent.ACTION_UP) pill.glideBody(-it.yVelocity); it.recycle() }
                speed = null
                pill.reading(false)
            }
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
