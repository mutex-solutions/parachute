package dev.parachute.android.ui

import android.content.Context
import android.content.res.Configuration
import android.graphics.BlendMode
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RadialGradient
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Shader
import android.graphics.Typeface
import android.os.SystemClock
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.view.HapticFeedbackConstants
import android.view.ViewGroup
import android.view.WindowInsets
import dev.parachute.android.assist.AssistantService
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.ceil
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin

/**
 * The pill: Parachute's one object on screen, at the top centre under the status bar. It draws every [UiState]
 * and grows in place between them on springs (design/tokens.md sections 3, 6 and 7). The view is the root of a
 * window across the top of the screen that never takes touches (so the pill can move and glow freely without the
 * window resizing every frame); touches reach it through the small touch window that [Overlay] keeps exactly
 * over the pill and that asks [hitAt] what was tapped.
 *
 * Layers, bottom to top: the body (here), the smoke and shadow ([DriftView], a child), then rim, mark, text and
 * controls (here, after the child).
 */
internal class PillView(context: Context) : ViewGroup(context) {
    /** A tappable part: [rect] is in pixels from the pill's top-left corner at its final size. */
    class Hit(val id: Int, val rect: RectF, val action: UiAction)

    private enum class Kind { IDLE, LISTENING, HEARD, PLAN, WORKING, APPROVAL, DONE, ERROR }
    private enum class Glyph { CANOPY, LISTEN, THINK, WORK, CHECK, BANG, RING }
    private enum class Control { NONE, CLOSE, STOP }

    /** One state laid out: sizes, texts and tappable parts. Built once per state change, drawn every frame. */
    private class Scene(
        val kind: Kind, val state: UiState,
        val w: Float, val h: Float, val radius: Float, val headerH: Float,
        val glyph: Glyph, val glyphColor: Int,
        val title: StaticLayout?, val sub: StaticLayout?, val subText: String,
        val control: Control,
        val body: StaticLayout?, val bodyWell: Boolean,
        val buttons: List<Pair<String, Boolean>>,
        val hits: List<Hit>,
        val preset: DriftPreset,
        /** The height of the header row's text block. */
        val textH: Float,
        /** Tells two layouts of the same kind apart (idle: with and without its word), so they cross-fade. */
        val variant: Int = 0,
        val hint: String = "",
        /** The height of the card's text as shown; less than the text's own when it [scrolls]. */
        val bodyH: Float = 0f,
        /** The question is longer than the card: it scrolls, and cannot be allowed before its end was on show. */
        val scrolls: Boolean = false,
    ) {
        val born = SystemClock.uptimeMillis()
        var subBorn = 0L
        /** When the headline last changed within the same layout (it fades in again). */
        var titleBorn = 0L
        /** The words before that, on their way out while the new ones come in. */
        var oldTitle: StaticLayout? = null
        var oldSub: StaticLayout? = null
        val titleText: String = title?.text?.toString().orEmpty()
    }

    val drift = DriftView(context)
    /** Called when the pill's final rectangle changes, so the touch window can follow. */
    var onTargetChanged: (() -> Unit)? = null
    /** Called when dark/light, the wallpaper palette or the screen's shape changed. */
    var onConfigured: (() -> Unit)? = null
    private var lastWidth = 0

    private var palette = Palette(context)
    private val dp = resources.displayMetrics.density
    private val sp = dp * resources.configuration.fontScale
    private var topInset = runCatching { screenTopInset() }.getOrDefault(0)

    private val titlePaint = text(15f, MEDIUM)
    private val subPaint = text(13f, REGULAR)
    private val metaPaint = text(12f, REGULAR).apply { fontFeatureSettings = "tnum"; textAlign = Paint.Align.RIGHT }
    private val askPaint = text(17f, MEDIUM)
    private val bodyPaint = text(14f, REGULAR)
    private val buttonPaint = text(14f, MEDIUM).apply { textAlign = Paint.Align.CENTER }
    // The seconds sit inside a ring of fixed size, so they grow with the font setting only as far as the ring allows.
    private val ringPaint = text(12f, Typeface.create("sans-serif", Typeface.BOLD)).apply {
        fontFeatureSettings = "tnum"; textAlign = Paint.Align.CENTER; textSize = 12f * dp * min(resources.configuration.fontScale, 1.15f)
    }
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND }
    private val path = Path()
    private val clip = Path()
    private val rect = RectF()
    private val tmp = RectF()
    private val ink = Rect()
    private var seatShader: RadialGradient? = null

    private var scene: Scene? = null
    private var previous: Scene? = null
    private var swapAt = 0L
    private val wSpring = Spring(0f, 273f, 0.80f)
    private val hSpring = Spring(0f, 273f, 0.80f)
    private val corner = Spring(0f, 273f, 0.80f)
    private val pop = Spring(0f, 439f, 0.62f)
    private val glyphPop = Spring(1f, 439f, 0.62f)
    private var shown = false
    private var opacity = 0f
    /** While the agent taps under the pill, everything but Stop steps back so the app shows through. */
    var ghost = false
        set(v) { if (field != v) { field = v; invalidate() } }
    /** Stop is not drawn here for a moment: the agent taps right under it and a spare Stop shows elsewhere. */
    var stopAway = false
        set(v) { if (field != v) { field = v; invalidate() } }
    /**
     * Only Stop is drawn: the notification shade is open while a task runs, and nothing of the pill but the way out
     * may lie over the quick-settings tiles.
     */
    var bare: Boolean
        get() = bareAmount >= 1f
        set(v) { bareAmount = if (v) 1f else 0f }
    /** How far the pill is put away under the shade: 1 = only Stop, 0 = all of it. In between while the card comes back. */
    var bareAmount = 0f
        set(v) { val to = v.coerceIn(0f, 1f); if (field != to) { field = to; invalidate() } }
    /** Answer buttons take no taps for [SETTLE_MS] from here (set when the card comes back from under the shade). */
    private var guardFrom = 0L
    fun rearm() { guardFrom = SystemClock.uptimeMillis() }
    private val vis: Float get() = opacity * (1f - bareAmount) * (if (ghost) 0.25f else 1f)
    private val visInk: Float get() = if (ghost) 0f else opacity * (1f - bareAmount)
    private var hiding = false
    private var hideAt = 0L
    private var onGone: (() -> Unit)? = null
    private var openedAt = 0L
    private var shakeAt = 0L
    private var approvalShownAt = 0L
    /** The long question on show: how far it is scrolled, how fast it still glides, and whether its end was seen. */
    private var scrollId = 0L
    private var scrollAt = 0f
    private var glide = 0f
    private var readAll = false
    private var lastFrame = 0L
    private var pressed = -1
    /** A state's second face: heard turns into "Thinking…", a step that takes long says so. */
    private var phase = 0
    /** When idle was entered from another state (0 = the pill opened idle): the "Still listening" chip shows for a while. */
    private var idleSince = 0L
    private var stepSince = 0L
    private val advance = Runnable {
        val s = scene
        if (s == null || !shown || hiding) return@Runnable
        if ((s.kind == Kind.HEARD || s.kind == Kind.IDLE) && phase == 0) { phase = 1; show(s.state) }
        if (s.kind == Kind.WORKING) { phase = 1; show(s.state) }
    }

    init {
        setWillNotDraw(false)
        addView(drift)
        haloText()
    }

    /** Text gets a soft halo in the body's colour, so it never sits directly on a bright wisp of smoke. */
    private fun haloText() {
        val c = Palette.withAlpha(palette.surface, 1f)
        for (p in listOf(titlePaint, subPaint, askPaint, metaPaint)) p.setShadowLayer(5 * dp, 0f, 0f, c)
    }

    private fun text(size: Float, face: Typeface) = TextPaint(Paint.ANTI_ALIAS_FLAG).apply { textSize = size * sp; typeface = face }

    /** Where the status bar or camera cutout ends. */
    fun setTopInset(px: Int) {
        if (px == topInset) return
        topInset = px
        onTargetChanged?.invoke()
        invalidate()
    }

    /**
     * The height of the status bar or the cutout, whichever is larger. Taken from the screen, not from this window:
     * the window may sit lower (see Overlay.setDrop), where it has no insets, and the value is needed before the
     * first layout.
     */
    private fun screenTopInset(): Int {
        val screen = (context.getSystemService(Context.WINDOW_SERVICE) as android.view.WindowManager).currentWindowMetrics.windowInsets
        return maxOf(screen.getInsetsIgnoringVisibility(WindowInsets.Type.statusBars()).top, screen.displayCutout?.safeInsetTop ?: 0)
    }

    fun reloadPalette() {
        palette = Palette(context)
        drift.palette = palette
        seatShader = null
        haloText()
        scene?.let { scene = build(it.state) }
        invalidate()
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) =
        setMeasuredDimension(MeasureSpec.getSize(widthMeasureSpec), MeasureSpec.getSize(heightMeasureSpec))

    override fun onApplyWindowInsets(insets: WindowInsets): WindowInsets {
        setTopInset(screenTopInset())
        return insets
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        onConfigured?.invoke()
        reloadPalette()
        requestLayout()
    }

    /** How much of the screen's top the pill needs right now, in pixels: its final rectangle plus halo and shadow. */
    fun neededHeight(): Int = targetBounds().bottom + ((DriftView.HALO_DP + 14) * dp).toInt()

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        drift.place(r - l, b - t)
        if (changed && r - l != lastWidth) { lastWidth = r - l; scene?.let { show(it.state) } }
    }

    // ---------------------------------------------------------------- states

    /** Draws [state]. Hidden and ActingAt are not the pill's business; [Overlay] handles them. */
    fun show(state: UiState) {
        val old = scene
        val oldState = old?.state
        val now = SystemClock.uptimeMillis()
        removeCallbacks(advance)
        when {
            state is UiState.Heard -> {
                if (oldState !is UiState.Heard || oldState.text != state.text) phase = 0
                if (phase == 0) postDelayed(advance, HEARD_MS)
            }
            state is UiState.Working -> {
                if (oldState !is UiState.Working || oldState.step != state.step) { phase = 0; stepSince = now }
                // A step that takes long shows its clock, and the clock ticks.
                postDelayed(advance, if (phase == 0) (STALL_MS - (now - stepSince)).coerceAtLeast(0L) else 1000L)
            }
            state is UiState.Idle -> {
                // Back from a task or a sentence: the capsule says once that it still listens, then shrinks.
                if (oldState != null && oldState !is UiState.Idle) { idleSince = now; phase = 0 }
                if (idleSince != 0L && phase == 0) postDelayed(advance, CHIP_MS)
            }
            else -> phase = 0
        }
        if (state !is UiState.Idle) idleSince = 0L
        val next = build(state) ?: return
        val reduce = Palette.reduceMotion(context)
        hiding = false
        onGone = null
        if (!shown) {
            shown = true
            openedAt = SystemClock.uptimeMillis()
            wSpring.snap(next.w); hSpring.snap(next.h); corner.snap(next.radius)
            pop.snap(if (reduce) 1f else 0f); pop.target = 1f
            opacity = if (reduce) 1f else 0f
            lastFrame = 0L
        } else if (old != null && old.kind == Kind.LISTENING && next.kind == Kind.HEARD && next.variant == 0) {
            // The same words, now final: nothing to animate.
        } else if (old != null && (old.kind != next.kind || old.variant != next.variant)) {
            previous = old
            swapAt = SystemClock.uptimeMillis()
            if (next.kind == Kind.ERROR && !reduce) shakeAt = swapAt
            if (next.glyph == Glyph.CHECK && !reduce) glyphPop.snap(0.6f)
            glyphPop.target = 1f
        } else if (old != null) {
            val subNew = old.subText != next.subText && phase == 0
            next.subBorn = if (subNew) now else old.subBorn
            next.oldSub = if (subNew) old.sub else old.oldSub
            val titleNew = old.titleText != next.titleText && next.kind == Kind.WORKING
            next.titleBorn = if (titleNew) now else old.titleBorn
            next.oldTitle = if (titleNew) old.title else old.oldTitle
        }
        if ((next.kind == Kind.APPROVAL || next.kind == Kind.PLAN) && old?.state != state) approvalShownAt = SystemClock.uptimeMillis()
        if (state is UiState.Approval && state.id != scrollId) { scrollId = state.id; scrollAt = 0f; glide = 0f; readAll = false }
        if (old?.kind != next.kind) haptic(next, first = old == null)
        scene = next
        readable()
        wSpring.target = next.w; hSpring.target = next.h; corner.target = next.radius
        // A card that closes is empty: it is gone in about 200 ms, without a bounce.
        for (s in listOf(wSpring, hSpring, corner)) if (closing()) s.pace(700f, 0.95f) else s.pace(273f, 0.80f)
        if (reduce) { wSpring.snap(next.w); hSpring.snap(next.h); corner.snap(next.radius) }
        if (state is UiState.Listening) drift.driver.raw = state.level.coerceIn(0f, 1f) else drift.driver.raw = 0f
        if (old == null || old.w != next.w || old.h != next.h) onTargetChanged?.invoke()
        invalidate()
    }

    /** A card is on its way to a lower pill and still clearly taller than it. */
    private fun closing() = hSpring.value > 1.1f * hSpring.target

    /** The question is longer than its card and its end was not on show yet: no yes. */
    private fun unread(s: Scene) = s.scrolls && !readAll

    /** Tells whoever hears a spoken yes that the open question can be allowed. */
    private fun readable() { scene?.let { s -> (s.state as? UiState.Approval)?.let { if (!unread(s)) UiBus.readable = it.id } } }

    private fun scrollRange(s: Scene) = if (s.scrolls) max((s.body?.height ?: 0) - s.bodyH, 0f) else 0f

    /** Moves the text of a long question by [dy] pixels. At its end the yes button comes on, and stays on. */
    fun scrollBody(dy: Float) {
        val s = scene?.takeIf { it.scrolls } ?: return
        val end = scrollRange(s)
        scrollAt = (scrollAt + dy).coerceIn(0f, end)
        if (!readAll && scrollAt >= end - 2 * dp) {
            readAll = true
            readable()
            performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        }
        invalidate()
    }

    /** The finger left a long question at [speed] pixels a second: the text glides on. */
    fun glideBody(speed: Float) { glide = if (Palette.reduceMotion(context)) 0f else speed; invalidate() }

    /** A screen reader's double tap on a long question shows its next lines. */
    fun pageBody() { scene?.let { scrollBody(it.bodyH * 0.8f) } }

    /** The finger is on the text of a question ([on]) or left it: the time to answer stands still meanwhile. */
    fun reading(on: Boolean) {
        if (on) glide = 0f
        (scene?.state as? UiState.Approval)?.clock?.hold(on, SystemClock.uptimeMillis())
    }

    /** Fades the pill away, then calls [gone]. */
    fun hide(gone: () -> Unit) {
        if (!shown) { gone(); return }
        hiding = true
        hideAt = SystemClock.uptimeMillis()
        onGone = gone
        invalidate()
    }

    val visible: Boolean get() = shown

    /** A light touch of the motor for the moments that matter (design/spec.md section 8). */
    private fun haptic(s: Scene, first: Boolean) {
        val tick = { c: Int -> performHapticFeedback(c) }
        when {
            s.kind == Kind.APPROVAL -> { tick(HapticFeedbackConstants.CLOCK_TICK); postDelayed({ tick(HapticFeedbackConstants.CLOCK_TICK) }, 90) }
            s.kind == Kind.DONE && s.glyph == Glyph.CHECK -> tick(HapticFeedbackConstants.CONFIRM)
            s.kind == Kind.ERROR || (s.kind == Kind.DONE && s.glyph == Glyph.BANG) -> tick(HapticFeedbackConstants.REJECT)
            first -> tick(HapticFeedbackConstants.GESTURE_START)
        }
    }

    /** False for the answer buttons of a question that has only just appeared: a tap meant for the app below must not answer it. */
    fun accepts(hit: Hit): Boolean = !(hit.id == ID_YES && scene?.let { unread(it) } == true) &&
        ((hit.id != ID_YES && hit.id != ID_NO) || scene?.kind != Kind.APPROVAL || SystemClock.uptimeMillis() - max(approvalShownAt, guardFrom) >= SETTLE_MS)

    /** [accepts] for the part of the pill that does [action] (a screen reader's double tap). */
    fun accepts(action: UiAction): Boolean = scene?.hits?.firstOrNull { it.action == action }?.let { accepts(it) } ?: false

    /** The pill in words, for screen readers. */
    fun describe(): String {
        val s = scene ?: return "Parachute"
        val words = when (val st = s.state) {
            is UiState.Idle -> if (AssistantService.hears) "open and listening. Tap to talk" else "open. Tap to talk"
            is UiState.Listening -> "listening. ${st.partial}"
            is UiState.Heard -> "heard: ${st.text}"
            is UiState.Plan -> "the plan: ${st.summary}. Buttons: Cancel, Start"
            is UiState.Working -> "working: ${st.title}. ${st.step}. Stop button at the right"
            is UiState.Approval -> if (st.message.isNotBlank()) "asks: ${s.titleText} ${st.message}. Two buttons: no on the left, yes on the right" else "asks: ${st.action}${if (st.subject.isBlank()) "" else ", for ${st.subject}"}? Two buttons: no on the left, yes on the right"
            is UiState.Done -> if (st.ok) "done: ${st.result}" else st.result
            is UiState.Error -> "problem: ${st.message}"
            else -> ""
        }
        return "Parachute, $words"
    }

    /** The pill's final rectangle on the screen, in pixels (the touch window sits exactly here). */
    fun targetBounds(): Rect {
        val s = scene ?: return Rect()
        val left = ((measuredWidthOrStage() - s.w) / 2f).toInt()
        val top = topInset + (TOP_GAP_DP * dp).toInt()
        return Rect(left, top, left + ceil(s.w).toInt(), top + ceil(s.h).toInt())
    }

    private fun measuredWidthOrStage() = if (getWidth() > 0) getWidth() else resources.displayMetrics.widthPixels

    /** What is under ([x], [y]), measured from the top-left corner of [targetBounds]. Controls win over the body. */
    fun hitAt(x: Float, y: Float): Hit? = scene?.hits?.firstOrNull { it.rect.contains(x, y) }

    /** Where Stop is on the screen, in pixels; null when the pill shows no Stop. */
    fun stopBounds(): Rect? {
        val hit = scene?.hits?.firstOrNull { it.id == ID_CONTROL && it.action is UiAction.Stop } ?: return null
        val b = targetBounds()
        return Rect(b.left + hit.rect.left.toInt(), b.top + hit.rect.top.toInt(), b.left + hit.rect.right.toInt(), b.top + hit.rect.bottom.toInt())
    }

    /** A part of the pill that takes touches: [rect] in pixels from the pill's top-left corner, its [label] for a screen reader. */
    class Zone(val rect: Rect, val label: String, val action: UiAction?, val body: Boolean, val scroll: Boolean = false)

    /**
     * The parts of the pill that take touches: the mark at the left, the round control, the answer buttons. The
     * text is not among them, so a touch on it goes to the app under the pill; only a question too long for its
     * card takes touches on its text, to scroll it.
     */
    fun touchZones(): List<Zone> {
        val s = scene ?: return emptyList()
        fun r(f: RectF) = Rect(f.left.toInt(), f.top.toInt(), ceil(f.right).toInt(), ceil(f.bottom).toInt())
        val out = ArrayList<Zone>()
        val head = min(s.headerH, 56 * dp)
        val control = s.hits.firstOrNull { it.id == ID_CONTROL }?.takeIf { s.control != Control.NONE }
        // A problem is tapped to fix it, and no task runs under it: its whole row takes the touch, up to the control.
        val markRight = if (s.kind == Kind.ERROR) (control?.rect?.left ?: s.w) else min(56 * dp, control?.rect?.left ?: s.w)
        out.add(Zone(Rect(0, 0, markRight.toInt(), head.toInt()), describe(), s.hits.firstOrNull { it.id == ID_BODY }?.action, true))
        control?.let { out.add(Zone(r(it.rect), if (it.action is UiAction.Stop) "Stop" else "Close Parachute", it.action, false)) }
        s.hits.firstOrNull { it.id == ID_NO }?.let { out.add(Zone(r(it.rect), s.buttons.getOrNull(0)?.first ?: "No", it.action, false)) }
        s.hits.firstOrNull { it.id == ID_YES }?.let { out.add(Zone(r(it.rect), s.buttons.getOrNull(1)?.first ?: "Yes", it.action, false)) }
        if (s.scrolls) {
            val box = Rect((16 * dp).toInt(), s.headerH.toInt(), (s.w - 16 * dp).toInt(), (s.headerH + s.bodyH + 24 * dp).toInt())
            out.add(Zone(box, "${s.body?.text}. Double tap for the next lines. ${unreadHint(s)}", null, false, scroll = true))
        }
        return out
    }

    fun setPressed(id: Int) { if (pressed != id) { pressed = id; invalidate() } }

    private fun build(state: UiState): Scene? {
        val screen = measuredWidthOrStage().toFloat()
        // One width for everything that has Stop in it, so Stop never moves during a task.
        // On a phone the pill reaches to 12 dp from the sides, so an app bar's icons under it are covered whole, never halved.
        val busy = if (screen <= 440 * dp) screen - 24 * dp else 352 * dp
        return when (state) {
            is UiState.Idle ->
                if (idleSince != 0L && phase == 0) row(Kind.IDLE, state, if (AssistantService.hears) "Still listening" else "Tap to talk", null, Glyph.CANOPY, Control.CLOSE, UiAction.Dismiss, UiAction.TapToTalk, IDLE_W_DP * dp, busy, 1, DriftPreset.IDLE, variant = 1)
                else row(Kind.IDLE, state, "", null, Glyph.CANOPY, Control.CLOSE, UiAction.Dismiss, UiAction.TapToTalk, IDLE_W_DP * dp, IDLE_W_DP * dp, 1, DriftPreset.IDLE)
            is UiState.Listening -> row(
                Kind.LISTENING, state, state.partial.trim().ifEmpty { "Listening…" }, null, Glyph.LISTEN, Control.CLOSE, UiAction.Dismiss,
                UiAction.TapToTalk, busy, busy, 2, DriftPreset.LISTEN, newest = true,
            )
            is UiState.Heard ->
                if (phase == 0) row(Kind.HEARD, state, state.text.trim(), null, Glyph.CANOPY, Control.CLOSE, UiAction.Dismiss, null, busy, busy, 2, DriftPreset.HEARD)
                else row(Kind.HEARD, state, "Thinking…", "“${state.text.trim()}”", Glyph.THINK, Control.STOP, UiAction.Stop, null, busy, busy, 1, DriftPreset.THINK, variant = 1)
            is UiState.Working -> {
                val task = state.title.trim()
                val steps = if (state.stepsDone == 1) "1 step done" else "${state.stepsDone} steps done"
                val secs = ((SystemClock.uptimeMillis() - stepSince) / 1000).coerceAtLeast(0)
                val sub = when {
                    phase == 1 -> "Still on it · %d:%02d".format(secs / 60, secs % 60)
                    state.stepsDone > 0 && task.isNotEmpty() -> fitTask(task, " · $steps", busy - TEXT_X_DP * dp - (8 + CONTROL_DP + PAD_DP) * dp)
                    state.stepsDone > 0 -> steps
                    else -> task
                }
                // Until the first step there is nothing to name: the pill is thinking about the task.
                if (state.step.isBlank()) row(Kind.WORKING, state, "Thinking…", if (task.isEmpty()) null else "“$task”", Glyph.THINK, Control.STOP, UiAction.Stop, null, busy, busy, 1, DriftPreset.THINK, variant = 2)
                else row(
                    Kind.WORKING, state, state.step.trim(), sub.ifEmpty { null }, Glyph.WORK, Control.STOP,
                    // With large type the step may take two lines, so it is read whole.
                    UiAction.Stop, null, busy, busy, if (resources.configuration.fontScale > 1.3f) 2 else 1, DriftPreset.WORK, variant = phase,
                )
            }
            is UiState.Done -> {
                val stopped = !state.ok && state.result.trim() == STOPPED
                // A result reads as a headline and its detail: the first sentence, then the rest.
                val all = state.result.trim().ifEmpty { if (state.ok) "Done" else "Not finished" }
                // With no sentence of its own, a good result says what was done: the request.
                val asked = state.request.trim().trimEnd('.').takeIf { state.ok && it.isNotEmpty() && all.trimEnd('.') == "Done" }
                // The core ran the task but could not check its end. That is not a failure, so nothing is red; it may
                // well not be done either, so what the agent believes stands under an honest headline.
                val unsure = !state.ok && all.startsWith(UNSURE)
                val cut = Regex("(?<=[.!?])\\s+|\\s+·\\s+").find(all)
                val head = if (stopped) "Stopped" else if (unsure) "I could not confirm this" else if (cut != null) all.substring(0, cut.range.first).trimEnd('.') else all.trimEnd('.')
                val rest = if (stopped) "I won’t do anything more." else if (unsure) all.removePrefix(UNSURE).trim().ifEmpty { "It may be done." } + " Please check." else asked ?: cut?.let { all.substring(it.range.last + 1).trim() }?.ifEmpty { null }
                row(
                    Kind.DONE, state, head, rest,
                    if (stopped || unsure) Glyph.CANOPY else if (state.ok) Glyph.CHECK else Glyph.BANG, Control.CLOSE, UiAction.Dismiss, UiAction.TapToTalk,
                    busy, busy, 2, if (stopped || unsure) DriftPreset.IDLE else if (state.ok) DriftPreset.DONE else DriftPreset.ERROR, subLines = 3,
                )
            }
            is UiState.Error -> {
                // A known problem is a headline and what to do about it; a tap on it leads to the place to fix it.
                val msg = state.message.trim().ifEmpty { "Something went wrong" }
                val tap = dev.parachute.android.app.Problems.tapHint(msg)
                val (head, rest) = if (msg.indexOf(". ") in 3..44) dev.parachute.android.app.Problems.split(msg) else msg to ""
                row(Kind.ERROR, state, head, rest.ifBlank { null }, Glyph.BANG, Control.CLOSE, UiAction.Dismiss, UiAction.Fix, busy, busy, if (rest.isBlank()) 3 else 1, DriftPreset.ERROR, subLines = 3, tail = tap)
            }
            is UiState.Plan -> card(
                Kind.PLAN, state, "Here’s the plan", if (state.deadlineAt > 0) Glyph.RING else Glyph.CANOPY, Control.CLOSE, UiAction.PlanAnswer(false), state.summary.trim(), false,
                "Cancel" to UiAction.PlanAnswer(false), "Start" to UiAction.PlanAnswer(true), busy, DriftPreset.ASK,
                hint = "Tap Start or say “yes”. No answer means no.", promise = "I’ll ask before anything risky.",
            )
            is UiState.Approval -> {
                // The buttons say what they do: the core asks with `click "Delete"` or `press Ctrl+Enter`, and the
                // name of the control on screen is the action. Anything else keeps its own first word if it is a verb.
                val what = state.action.trim()
                val tapped = Regex("^click \"(.*)\"$", RegexOption.DOT_MATCHES_ALL).find(what)?.groupValues?.get(1)?.trim()?.replace(Regex("\\s+"), " ")
                val verb = what.substringBefore(' ').lowercase().takeIf { it in VERBS }
                // `press Enter in com.app (may send a message)`: say what it may do, not the name of a package.
                val mayPress = Regex("^(press \\S+|type text with a line break) in .*\\(may send a message\\)$").find(what)?.groupValues?.get(1)
                // The words of the message are on the screen: they are the question, and nothing else is in the box.
                val send = state.message.isNotBlank() && (mayPress != null || tapped?.substringBefore(' ')?.lowercase() in SENDS)
                val toWhom = "Send message to ${state.to}?".takeIf { state.to.isNotBlank() && Layout.getDesiredWidth(it, askPaint) <= busy - (TEXT_X_DP + 56) * dp }
                // `Change the system setting “Dark theme”`: the thing in quotes is what the question is about.
                val thing = Regex("[“\"]([^”\"]{2,24})[”\"]").find(what)?.groupValues?.get(1)?.trim()
                val named = tapped?.takeIf { it.length in 2..16 && it.count { c -> c == ' ' } <= 1 }
                // What the tap is about, when the screen says it: "1m Timer · 00:51" and the app, not the button again.
                // A label under the button that only repeats a word of it ("SMS" under "Send SMS") names nothing.
                val subject = state.subject.trim().takeUnless { it.lowercase() in tapped?.lowercase()?.split(' ').orEmpty() }.orEmpty().let { if (it.length <= 22) it else it.take(21).trimEnd() + "…" }
                val where = if (state.app.isBlank()) "on this screen" else "in ${state.app.trim()}"
                val about = "Parachute is about to tap “$tapped” $where."
                val lead = if (send) (if (state.to.isNotBlank() && toWhom == null) "To ${state.to}" else "") else if (subject.isEmpty() || tapped == null) "" else listOf(state.subject.trim(), state.detail.trim()).filter { it.isNotEmpty() }.joinToString(" · ")
                val (body, no, yes) = when {
                    send -> Triple(state.message.trim(), "Don’t send", "Send")
                    named != null -> Triple(about, "Don’t ${lower(named)}", named.replaceFirstChar { it.uppercase() })
                    tapped != null -> Triple(about, "Don’t tap", "Tap it")
                    mayPress != null -> Triple("This may send your message. Check the text and who it goes to on the screen first.", "Don’t send", "Send")
                    what.startsWith("press ") -> Triple("Press ${what.removePrefix("press ")}", "Don’t press", "Press")
                    verb != null -> Triple("Parachute is about to ${what.replaceFirstChar { it.lowercase() }}".let { if (it.last() in ".!?…") it else "$it." }, "Don’t $verb", verb.replaceFirstChar { it.uppercase() })
                    else -> Triple(what.replaceFirstChar { it.uppercase() }, "Don’t do it", "Do it")
                }
                card(
                    Kind.APPROVAL, state, when {
                        send -> toWhom ?: "Send this message?"
                        named != null && subject.isNotEmpty() && ' ' !in named -> "${named.replaceFirstChar { it.uppercase() }} “$subject”?"
                        named != null -> "Tap “$named”?"
                        tapped != null -> "Tap this?"
                        mayPress != null -> "Send this message?"
                        verb != null && thing != null -> "$yes “$thing”?"
                        verb != null -> "$yes this?"
                        else -> "Go ahead with this?"
                    }, Glyph.RING, Control.STOP, UiAction.Stop, body, true,
                    no to UiAction.Answer(state.id, false), yes to UiAction.Answer(state.id, true), busy, DriftPreset.APPROVE,
                    hint = if (send && state.to.isBlank()) "Check on the screen who it goes to." else if (state.payment) "A payment needs a tap. No answer means no." else if (dev.parachute.android.assist.AssistantService.isOpen) "Say yes or no. No answer means no." else "No answer means no.", lead = lead,
                )
            }
            else -> null
        }
    }

    /** A button's name inside a sentence: "Send SMS" is "send SMS". */
    private fun lower(name: String) = name.split(' ').joinToString(" ") { w -> if (w.length > 1 && w == w.uppercase()) w else w.lowercase() }

    /** [task] + [tail] on one line: when it is too long the task is shortened, the count after it stays whole. */
    private fun fitTask(task: String, tail: String, w: Float): String {
        if (Layout.getDesiredWidth(task + tail, subPaint) <= w) return task + tail
        val room = w - Layout.getDesiredWidth(tail, subPaint) - 1f
        return TextUtils.ellipsize(task, subPaint, max(room, 0f), TextUtils.TruncateAt.END).toString() + tail
    }

    private fun lay(text: CharSequence, p: TextPaint, w: Float, lines: Int, at: TextUtils.TruncateAt = TextUtils.TruncateAt.END): StaticLayout =
        StaticLayout.Builder.obtain(text, 0, text.length, p, max(ceil(w).toInt(), 1))
            .setMaxLines(lines).setEllipsize(at).setIncludePad(false).setLineSpacing(0f, if (p === bodyPaint) 1.16f else 1f).build()

    /** Lays out the newest words of [text]: when it is longer than [lines] lines, words are dropped from the start. */
    private fun layNewest(text: String, p: TextPaint, w: Float, lines: Int): StaticLayout {
        var t = text
        var l = lay(t, p, w, Int.MAX_VALUE)
        var guard = 0
        while (l.lineCount > lines && guard++ < 200) {
            val cut = t.indexOf(' ', if (t.startsWith("…")) 2 else 1)
            if (cut < 0) break
            t = "…" + t.substring(cut + 1)
            l = lay(t, p, w, Int.MAX_VALUE)
        }
        return if (l.lineCount > lines) lay(t, p, w, lines) else l
    }

    /** A one-row pill: mark, text (one to three lines), an optional second line, meta and one round control. */
    private fun row(
        kind: Kind, state: UiState, title: String, sub: String?, glyph: Glyph, control: Control, controlAction: UiAction,
        bodyAction: UiAction?, minW: Float, maxW: Float, lines: Int, preset: DriftPreset,
        newest: Boolean = false, variant: Int = 0, subLines: Int = 1, tail: String? = null,
    ): Scene {
        val left = TEXT_X_DP * dp
        val right = 8 * dp + CONTROL_DP * dp + PAD_DP * dp
        val room = maxW - left - right
        val wanted = max(Layout.getDesiredWidth(title, titlePaint) + (if (newest) 8 * dp else 0f), if (sub != null) Layout.getDesiredWidth(sub, subPaint) else 0f)
        val textW = min(ceil(wanted) + 1f, room)
        val w = (left + textW + right).coerceIn(minW, maxW)
        val inner = w - left - right
        val t = if (newest) layNewest(title, titlePaint, inner - 6 * dp, lines) else lay(title, titlePaint, inner, lines)
        val s = sub?.let {
            // What a tap does closes the second line, in bold.
            val words: CharSequence = if (tail == null) it else android.text.SpannableStringBuilder(it).append(" ").apply {
                val at = length; append(tail); setSpan(android.text.style.StyleSpan(Typeface.BOLD), at, length, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            }
            lay(words, subPaint, inner, subLines)
        }
        val textH = t.height + (s?.let { it.height + 2 * dp } ?: 0f)
        val h = max(if (kind == Kind.IDLE) H_DP * dp else ROW_DP * dp, textH + 22 * dp)
        val hits = ArrayList<Hit>()
        hits.add(Hit(ID_CONTROL, RectF(w - 50 * dp, 0f, w, min(h, 56 * dp)), controlAction))
        if (bodyAction != null) hits.add(Hit(ID_BODY, RectF(0f, 0f, w, h), bodyAction))
        val color = when {
            // One colour for "it did not work", the same as the smoke behind it. Amber is kept for questions.
            kind == Kind.ERROR || kind == Kind.DONE && glyph == Glyph.BANG -> palette.err
            kind == Kind.DONE -> palette.ok
            else -> palette.onSurface
        }
        return Scene(kind, state, w, h, min(h / 2f, 28 * dp), h, glyph, color, t, s, sub.orEmpty(), control, null, false, emptyList(), hits, preset, textH, variant)
    }

    /** An expanded pill: a header row, the text in question and two buttons. */
    private fun card(
        kind: Kind, state: UiState, title: String, glyph: Glyph, control: Control, controlAction: UiAction, body: String, well: Boolean,
        no: Pair<String, UiAction>, yes: Pair<String, UiAction>, w: Float, preset: DriftPreset, hint: String = "", promise: String = "",
        lead: String = "",
    ): Scene {
        val headerH = 56 * dp
        val t = lay(title, askPaint, w - TEXT_X_DP * dp - 56 * dp, 1)
        val pad = 16 * dp
        val wellPad = if (well) 12 * dp else 0f
        val text: CharSequence = if (lead.isNotEmpty()) android.text.SpannableStringBuilder(lead).apply {
            // The thing in question first, in bold; what will be done to it under it.
            setSpan(android.text.style.StyleSpan(Typeface.BOLD), 0, length, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
            append("\n"); append(body)
        } else if (promise.isEmpty()) body.ifEmpty { "…" } else android.text.SpannableStringBuilder(body.ifEmpty { "…" }).apply {
            // The promise stands on its own line, in bold.
            append("\n"); val at = length; append(promise)
            setSpan(android.text.style.StyleSpan(Typeface.BOLD), at, length, android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
        }
        val b = lay(text, bodyPaint, w - 2 * pad - 2 * wellPad, if (well) Int.MAX_VALUE else CARD_LINES)
        val scrolls = b.lineCount > CARD_LINES
        val shownH = if (scrolls) b.getLineBottom(CARD_LINES - 1).toFloat() else b.height.toFloat()
        val bodyH = shownH + 2 * wellPad
        val buttonsTop = headerH + bodyH + 14 * dp
        val hintH = if (hint.isEmpty()) 0f else HINT_H_DP * dp
        val h = buttonsTop + BUTTON_H_DP * dp + 14 * dp + hintH
        val half = (w - 2 * pad - 8 * dp) / 2f
        val hits = listOf(
            Hit(ID_CONTROL, RectF(w - 56 * dp, 0f, w, headerH), controlAction),
            Hit(ID_NO, RectF(pad, buttonsTop - 4 * dp, pad + half, h - hintH - 6 * dp), no.second),
            Hit(ID_YES, RectF(pad + half + 8 * dp, buttonsTop - 4 * dp, w - pad, h - hintH - 6 * dp), yes.second),
        )
        return Scene(
            kind, state, w, h, 28 * dp, headerH, glyph, if (kind == Kind.APPROVAL) palette.warn else palette.onSurface, t, null, "",
            control, b, well, listOf(no.first to false, yes.first to true), hits, preset, t.height.toFloat(), 0,
            hint, shownH, scrolls,
        )
    }

    /** What to do before a long question can be answered with yes: "Scroll to the end to send." */
    private fun unreadHint(s: Scene): String {
        val yes = s.buttons.getOrNull(1)?.first?.lowercase().orEmpty()
        return if (yes in VERBS) "Scroll to the end to $yes." else "Scroll to the end to say yes."
    }

    // ---------------------------------------------------------------- drawing

    override fun onDraw(canvas: Canvas) {
        val s = scene ?: return
        if (!shown) return
        val now = SystemClock.uptimeMillis()
        val dt = if (lastFrame == 0L) 0.016f else ((now - lastFrame) / 1000f).coerceAtMost(0.05f)
        lastFrame = now
        val reduce = Palette.reduceMotion(context)
        wSpring.step(dt); hSpring.step(dt); corner.step(dt); pop.step(dt); glyphPop.step(dt)

        // Appear and dismiss.
        var scale = 0.72f + 0.28f * pop.value
        var dy = (1f - pop.value.coerceIn(0f, 1f)) * -10f * dp
        if (hiding) {
            val k = ((now - hideAt) / 160f).coerceIn(0f, 1f)
            opacity = min(opacity, 1f - k)
            scale *= 1f - 0.08f * k
            dy -= 6f * dp * k
            if (k >= 1f) {
                shown = false; hiding = false; scene = null; previous = null
                drift.pill.setEmpty(); drift.invalidate()
                onGone?.also { onGone = null }?.invoke()
                return
            }
        } else if (opacity < 1f) {
            opacity = min(1f, opacity + dt / 0.18f)
        }
        var dx = 0f
        if (shakeAt != 0L) {
            val k = (now - shakeAt) / 400f
            if (k >= 1f) shakeAt = 0L else dx = 6f * dp * sin(k * 3f * 2f * PI.toFloat()) * (1f - k)
        }
        val w = wSpring.value * scale
        val h = hSpring.value * scale
        val cx = getWidth() / 2f + dx
        val top = topInset + TOP_GAP_DP * dp + dy
        rect.set(cx - w / 2f, top, cx + w / 2f, top + h)
        val r = min(corner.value * scale, h / 2f)

        // The body.
        paint.style = Paint.Style.FILL
        paint.shader = null
        // Android cannot blur what is behind an overlay, so the taller the pill, the more solid its body: what
        // is underneath must never read through a question.
        val solid = ((h - H_DP * dp) / (30 * dp)).coerceIn(0f, 1f)
        val base = Color.alpha(palette.surface) / 255f
        paint.color = Palette.withAlpha(palette.surface, (base + (1f - base) * solid) * vis)
        if (drift.forceFallback || android.os.Build.VERSION.SDK_INT < android.os.Build.VERSION_CODES.TIRAMISU) {
            paint.setShadowLayer(12 * dp, 0f, 4 * dp, Palette.withAlpha(Color.BLACK, (if (palette.dark) 0.28f else 0.16f) * opacity))
        } else {
            paint.clearShadowLayer()
        }
        canvas.drawRoundRect(rect, r, r, paint)
        paint.clearShadowLayer()

        // The smoke: its numbers move every frame, its picture as often as the state needs.
        val d = drift.driver
        d.reduce = reduce
        d.closing = closing() && !hiding
        if (glide != 0f) {
            scrollBody(glide * dt)
            glide *= exp(-dt / 0.22f)
            if (abs(glide) < 20 * dp || scrollAt <= 0f || scrollAt >= scrollRange(s)) glide = 0f
        }
        d.set(
            when {
                hiding -> DriftPreset.CLOSE
                now - openedAt < 420 -> DriftPreset.OPEN
                else -> s.preset
            },
        )
        d.frame(dt, palette.colors(d.wants()))
        drift.pill.set(rect)
        drift.radius = r
        drift.markX = rect.left + MARK_CX_DP * dp * scale
        drift.markY = rect.top + min(min(s.headerH, 56 * dp) * scale, h) / 2f
        drift.pillAlpha = visInk
        // The quiet zone: from the text's left edge to the control, as tall as the text block (cards: the whole body).
        val quietTop = if (s.body != null) rect.top + 6 * dp else rect.top + (h - min(h - 16 * dp, s.textH + 6 * dp)) / 2f
        val quietBottom = if (s.body != null) rect.bottom - 8 * dp else rect.bottom - (h - min(h - 16 * dp, s.textH + 6 * dp)) / 2f
        drift.text.set(rect.left + (TEXT_X_DP - 4) * dp, quietTop, rect.right - (if (s.body != null) 10 else 50) * dp, quietBottom)
        val moving = !wSpring.settled || !hSpring.settled || !pop.settled || previous != null || opacity < 1f || shakeAt != 0L || hiding
        val every = when {
            moving -> 1
            d.calmNow -> 4
            d.preset == DriftPreset.ASK || d.preset == DriftPreset.APPROVE || d.preset == DriftPreset.HEARD -> 2
            else -> 1
        }
        // Redraw as often as the state needs: every frame while something moves or the smoke is lively, a few times
        // a second when it only drifts, and not at all when motion is reduced and nothing changes.
        drift.invalidate()
        val live = s.kind == Kind.WORKING || s.kind == Kind.APPROVAL || s.kind == Kind.PLAN || s.kind == Kind.LISTENING
        when {
            reduce && !moving && !live -> Unit
            reduce && !moving -> postInvalidateDelayed(250)
            every == 1 -> postInvalidateOnAnimation()
            else -> postInvalidateDelayed(16L * every - 6)
        }
    }

    override fun dispatchDraw(canvas: Canvas) {
        super.dispatchDraw(canvas)
        val s = scene ?: return
        if (!shown || rect.isEmpty) return
        val now = SystemClock.uptimeMillis()
        val r = drift.radius

        // Rim: a hairline all round and a soft highlight along the top.
        stroke.shader = null
        stroke.strokeWidth = dp
        stroke.color = Palette.fade(palette.hairline, vis)
        tmp.set(rect); tmp.inset(dp / 2f, dp / 2f)
        canvas.drawRoundRect(tmp, r, r, stroke)
        stroke.shader = LinearGradient(
            0f, rect.top, 0f, rect.top + min(rect.height() / 2f, 24 * dp),
            Palette.withAlpha(Color.WHITE, (if (palette.dark) 0.10f else 0.60f) * opacity), Color.TRANSPARENT, Shader.TileMode.CLAMP,
        )
        canvas.drawRoundRect(tmp, r, r, stroke)
        stroke.shader = null

        clip.reset()
        clip.addRoundRect(rect, r, r, Path.Direction.CW)
        canvas.save()
        canvas.clipPath(clip)
        val prev = previous
        val reduce = Palette.reduceMotion(context)
        if (prev != null) {
            val t = (now - swapAt).toFloat()
            val out = 1f - (t / (if (reduce) 150f else 70f)).coerceIn(0f, 1f)
            // The new words start in the frame in which the old ones are nearly gone: no empty pill between them.
            val since = t - (if (reduce) 150f else 45f)
            val into = if (since < 0f) 0f else (0.25f + 0.75f * since / 130f).coerceIn(0f, 1f)
            // The control is not part of the swap when both sides have the same one: Stop never fades or moves.
            val shared = prev.control == s.control
            if (out > 0f) drawScene(canvas, prev, out * visInk, if (reduce) 0f else -3 * dp * (1f - out), now, false)
            // The new content comes in from a quarter visible, never from nothing: no blank frame.
            drawScene(canvas, s, into * visInk, if (reduce) 0f else 4 * dp * (1f - into), now, false)
            // The control changes with the content, in the same frame: the old one is gone at once and the new one
            // fades in at its final place (Stop never shows over Close or the other way round).
            val ca = if (shared) 1f else (t / 120f).coerceIn(0f, 1f)
            drawControl(canvas, s.control, rect.right - PAD_DP * dp - CONTROL_DP * dp / 2f, rect.top + min(s.headerH, ROW_DP * dp) / 2f, opacity * ca)
            if (into >= 1f) previous = null
        } else {
            drawScene(canvas, s, visInk, 0f, now, false)
            drawControl(canvas, s.control, rect.right - PAD_DP * dp - CONTROL_DP * dp / 2f, rect.top + min(s.headerH, ROW_DP * dp) / 2f, opacity)
        }
        canvas.restore()
    }

    private fun drawScene(canvas: Canvas, s: Scene, alpha: Float, rise: Float, now: Long, withControl: Boolean) {
        if (alpha <= 0.003f) return
        val left = rect.left
        val right = rect.right
        val top = rect.top + rise
        val rowMid = top + min(min(s.headerH, 56 * dp), max(rect.height(), H_DP * dp * 0.6f)) / 2f
        drawGlyph(canvas, s, left + MARK_CX_DP * dp, rowMid, alpha, now)

        // Text block of the header row.
        val tx = left + TEXT_X_DP * dp
        val title = s.title
        if (title != null) {
            val blockH = title.height + (s.sub?.let { it.height + 2 * dp } ?: 0f)
            val ty = if (s.body != null) top + (s.headerH - title.height) / 2f else top + (s.h - blockH) / 2f
            val tk = if (s.titleBorn == 0L) 1f else ((now - s.titleBorn) / 160f).coerceIn(0f, 1f)
            // While the pill changes its width, no letter runs under the control: the text is cut where its own room ends, 7 dp before it.
            val clip = canvas.save()
            if (s.body == null) canvas.clipRect(left, rect.top - 40 * dp, right - PAD_DP * dp - CONTROL_DP * dp - 7 * dp, rect.bottom + 40 * dp)
            // Old words out in 120 ms, new ones in over 160 ms, both from the same moment: the row is never empty.
            s.oldTitle?.let { was ->
                val gone = if (s.titleBorn == 0L) 1f else ((now - s.titleBorn) / 120f).coerceIn(0f, 1f)
                if (gone >= 1f) s.oldTitle = null else {
                    was.paint.color = Palette.fade(palette.onSurface, alpha * (1f - gone))
                    canvas.save(); canvas.translate(tx, ty - 3 * dp * gone); was.draw(canvas); canvas.restore()
                }
            }
            title.paint.color = Palette.fade(palette.onSurface, alpha * tk)
            canvas.save(); canvas.translate(tx, ty + 4 * dp * (1f - tk)); title.draw(canvas); canvas.restore()
            if (s.kind == Kind.LISTENING && (now / 500) % 2 == 0L && (s.state as UiState.Listening).partial.isNotBlank()) {
                // The caret after the newest word: the pill is still listening.
                val last = title.lineCount - 1
                val x = tx + title.getLineRight(last) + 3 * dp
                paint.style = Paint.Style.FILL
                paint.color = Palette.fade(palette.smoke[0], alpha)
                tmp.set(x, ty + title.getLineTop(last) + 2 * dp, x + 2 * dp, ty + title.getLineBottom(last) - 2 * dp)
                canvas.drawRoundRect(tmp, dp, dp, paint)
            }
            s.sub?.let { sub ->
                val k = if (s.subBorn == 0L) 1f else ((now - s.subBorn) / 160f).coerceIn(0f, 1f)
                s.oldSub?.let { was ->
                    val gone = if (s.subBorn == 0L) 1f else ((now - s.subBorn) / 120f).coerceIn(0f, 1f)
                    if (gone >= 1f) s.oldSub = null else {
                        was.paint.color = Palette.fade(palette.onSurface2, alpha * (1f - gone))
                        canvas.save(); canvas.translate(tx, ty + title.height + 2 * dp); was.draw(canvas); canvas.restore()
                    }
                }
                sub.paint.color = Palette.fade(palette.onSurface2, alpha * k)
                canvas.save(); canvas.translate(tx, ty + title.height + 2 * dp + 4 * dp * (1f - k)); sub.draw(canvas); canvas.restore()
            }
            canvas.restoreToCount(clip)
        }

        // Control: always the same spot, measured from the right edge.
        val ccx = right - PAD_DP * dp - CONTROL_DP * dp / 2f
        val ccy = top + min(s.headerH, 56 * dp) / 2f
        if (withControl) drawControl(canvas, s.control, ccx, ccy, alpha)

        // Card body and buttons.
        val body = s.body ?: return
        val pad = 16 * dp
        val wellPad = if (s.bodyWell) 12 * dp else 0f
        val by = top + s.headerH
        if (s.bodyWell) {
            paint.color = Palette.fade(palette.fill, alpha)
            tmp.set(left + pad, by, right - pad, by + s.bodyH + 2 * wellPad)
            canvas.drawRoundRect(tmp, 12 * dp, 12 * dp, paint)
        }
        body.paint.color = Palette.fade(palette.onSurface, alpha)
        if (s.scrolls) drawScrolled(canvas, s, body, left + pad + wellPad, by + wellPad, right - pad - wellPad, alpha)
        else { canvas.save(); canvas.translate(left + pad + wellPad, by + wellPad); body.draw(canvas); canvas.restore() }
        val hintH = if (s.hint.isEmpty()) 0f else HINT_H_DP * dp
        val buttonsTop = top + s.h - 14 * dp - BUTTON_H_DP * dp - hintH
        // A question that has only just appeared does not take taps yet, and shows it.
        val settling = s.kind == Kind.APPROVAL && now - approvalShownAt < SETTLE_MS
        val ba = if (settling) alpha * 0.6f else alpha
        val unread = unread(s)
        if (s.hint.isNotEmpty()) {
            subPaint.color = Palette.fade(palette.onSurface3, alpha)
            subPaint.textAlign = Paint.Align.CENTER
            canvas.drawText(if (unread) unreadHint(s) else s.hint, rect.centerX(), top + s.h - 13 * dp, subPaint)
            subPaint.textAlign = Paint.Align.LEFT
        }
        val half = (rect.width() - 2 * pad - 8 * dp) / 2f
        s.buttons.forEachIndexed { i, (label, primary) ->
            val bl = left + pad + i * (half + 8 * dp)
            tmp.set(bl, buttonsTop, bl + half, buttonsTop + BUTTON_H_DP * dp)
            val down = pressed == (if (primary) ID_YES else ID_NO)
            val ba = if (primary && unread) alpha * 0.4f else ba
            paint.color = Palette.fade(
                when {
                    primary && unread -> palette.fill
                    primary && down -> Palette.mix(palette.primary, palette.onPrimary, 0.18f)
                    primary -> palette.primary
                    down -> palette.fillPress
                    else -> palette.fill
                }, ba,
            )
            canvas.drawRoundRect(tmp, tmp.height() / 2f, tmp.height() / 2f, paint)
            buttonPaint.color = Palette.fade(if (primary && !unread) Palette.withAlpha(palette.onPrimary, 1f) else palette.onSurface, ba)
            canvas.drawText(label, tmp.centerX(), tmp.centerY() - (buttonPaint.ascent() + buttonPaint.descent()) / 2f, buttonPaint)
        }
    }

    /** The text of a long question in its window: it fades over 24 dp where it goes on, and a thin bar shows the place. */
    private fun drawScrolled(canvas: Canvas, s: Scene, body: StaticLayout, x: Float, y: Float, right: Float, alpha: Float) {
        val end = scrollRange(s)
        val at = scrollAt.coerceIn(0f, end)
        val fade = 24 * dp
        val layer = canvas.saveLayer(x, y, right, y + s.bodyH, null)
        canvas.save(); canvas.translate(x, y - at); body.draw(canvas); canvas.restore()
        // Each edge fades only as far as there is text beyond it, so the first and the last line end up fully clear.
        paint.style = Paint.Style.FILL
        paint.color = Color.BLACK
        paint.blendMode = BlendMode.DST_OUT
        for ((edge, inner, beyond) in listOf(Triple(y, y + fade, at), Triple(y + s.bodyH, y + s.bodyH - fade, end - at))) {
            if (beyond <= 0f) continue
            val k = (beyond / fade).coerceAtMost(1f)
            paint.shader = LinearGradient(0f, edge, 0f, inner, Palette.withAlpha(Color.BLACK, k), Color.TRANSPARENT, Shader.TileMode.CLAMP)
            canvas.drawRect(x, min(edge, inner), right, max(edge, inner), paint)
        }
        paint.shader = null
        paint.blendMode = null
        canvas.restoreToCount(layer)
        val bar = s.bodyH * s.bodyH / max(body.height, 1)
        val top = y + (s.bodyH - bar) * (if (end > 0f) at / end else 0f)
        paint.color = Palette.fade(palette.onSurface, 0.45f * alpha)
        tmp.set(right + 5 * dp, top, right + 8 * dp, top + bar)
        canvas.drawRoundRect(tmp, 1.5f * dp, 1.5f * dp, paint)
    }

    private fun drawControl(canvas: Canvas, control: Control, cx: Float, cy: Float, alpha: Float) {
        if (control == Control.NONE || (stopAway && control == Control.STOP)) return
        val down = pressed == ID_CONTROL
        val rr = CONTROL_DP * dp / 2f
        paint.style = Paint.Style.FILL
        if (control == Control.STOP) {
            // Stop is always the same red with a white square, whatever the wallpaper says.
            val red = if (palette.dark) 0xFFDF405B.toInt() else 0xFFD3304D.toInt()
            paint.color = Palette.fade(if (down) Palette.mix(red, Color.BLACK, 0.22f) else red, alpha)
            canvas.drawCircle(cx, cy, rr, paint)
            paint.color = Palette.fade(Color.WHITE, alpha)
            tmp.set(cx - 6.5f * dp, cy - 6.5f * dp, cx + 6.5f * dp, cy + 6.5f * dp)
            canvas.drawRoundRect(tmp, 3 * dp, 3 * dp, paint)
        } else {
            paint.color = Palette.fade(if (down) palette.fillPress else palette.fill, alpha)
            canvas.drawCircle(cx, cy, rr, paint)
            stroke.strokeWidth = 1.75f * dp
            stroke.color = Palette.fade(palette.onSurface2, alpha)
            val k = 4.5f * dp
            canvas.drawLine(cx - k, cy - k, cx + k, cy + k, stroke)
            canvas.drawLine(cx - k, cy + k, cx + k, cy - k, stroke)
        }
    }

    /**
     * The mark: a parachute canopy in a 24 x 24 box (design/spec.md section 1.1). The dome never changes; the
     * lower half and the motion say what the pill is doing.
     */
    private fun drawGlyph(canvas: Canvas, s: Scene, cx: Float, cy: Float, alpha: Float, now: Long) {
        val t = now / 1000f
        if (s.glyph == Glyph.RING) { drawRing(canvas, s, cx, cy, alpha, now); return }
        // The seat: a soft patch of the body colour, so the mark stays readable with the brightest smoke behind it.
        val seatR = (MARK_DP / 2f + 7f) * dp
        val seat = seatShader ?: RadialGradient(
            0f, 0f, seatR, intArrayOf(Palette.withAlpha(palette.surface, 0.58f), Palette.withAlpha(palette.surface, 0.40f), Palette.withAlpha(palette.surface, 0f)),
            floatArrayOf(0f, 0.55f, 1f), Shader.TileMode.CLAMP,
        ).also { seatShader = it }
        canvas.save()
        canvas.translate(cx, cy)
        paint.style = Paint.Style.FILL
        paint.shader = seat
        paint.alpha = (255 * alpha).toInt()
        canvas.drawCircle(0f, 0f, seatR, paint)
        paint.shader = null
        paint.alpha = 255
        canvas.restore()
        canvas.save()
        val unit = MARK_DP / 24f * dp
        canvas.translate(cx - 12 * unit, cy - 12.2f * unit)
        canvas.scale(unit, unit)
        val still = Palette.reduceMotion(context)
        if (!still) when (s.glyph) {
            // Thinking: the canopy sways round its payload. Working: it bobs.
            Glyph.THINK -> canvas.rotate(13f * sin(t * 2f * PI.toFloat() / 1.8f), 12f, 20.6f)
            Glyph.WORK -> canvas.translate(0f, 0.6f - 0.6f * cos(t * 2f * PI.toFloat() / 2.2f))
            Glyph.CHECK -> { val k = glyphPop.value; canvas.scale(k, k, 12f, 12.6f) }
            else -> Unit
        }
        stroke.strokeWidth = 2f
        stroke.color = Palette.fade(palette.onSurface, alpha)
        path.reset()
        path.moveTo(3.6f, 11.4f)
        path.cubicTo(3.6f, 6.4f, 7.4f, 3f, 12f, 3f); path.cubicTo(16.6f, 3f, 20.4f, 6.4f, 20.4f, 11.4f)
        path.quadTo(17.6f, 9.3f, 14.8f, 11.4f); path.quadTo(12f, 9.3f, 9.2f, 11.4f); path.quadTo(6.4f, 9.3f, 3.6f, 11.4f)
        path.close()
        paint.style = Paint.Style.FILL
        paint.color = Palette.fade(palette.onSurface, alpha * 0.16f)
        canvas.drawPath(path, paint)
        canvas.drawPath(path, stroke)
        paint.style = Paint.Style.FILL
        when (s.glyph) {
            Glyph.CHECK -> {
                // The tick draws itself in: (8.2, 17.4) to (10.9, 20.1) to (15.8, 14.7).
                val k = if (still) 1f else ((now - s.born) / 350f).coerceIn(0f, 1f)
                val a = 3.82f; val b = 7.26f
                val d = k * (a + b)
                stroke.strokeWidth = 2f
                stroke.color = Palette.fade(s.glyphColor, alpha)
                path.reset(); path.moveTo(8.2f, 17.4f)
                val ka = min(d / a, 1f)
                path.lineTo(8.2f + 2.7f * ka, 17.4f + 2.7f * ka)
                if (d > a) { val kb = (d - a) / b; path.lineTo(10.9f + 4.9f * kb, 20.1f - 5.4f * kb) }
                canvas.drawPath(path, stroke)
            }
            Glyph.BANG -> {
                stroke.strokeWidth = 2f
                stroke.color = Palette.fade(s.glyphColor, alpha)
                canvas.drawLine(12f, 14.4f, 12f, 18.2f, stroke)
                paint.color = Palette.fade(s.glyphColor, alpha)
                canvas.drawCircle(12f, 21.4f, 1.25f, paint)
            }
            else -> {
                canvas.drawLine(3.6f, 11.4f, 12f, 20f, stroke)
                canvas.drawLine(20.4f, 11.4f, 12f, 20f, stroke)
                stroke.strokeWidth = 1.3f
                stroke.color = Palette.fade(palette.onSurface, alpha * 0.6f)
                canvas.drawLine(9.2f, 11.4f, 12f, 20f, stroke)
                canvas.drawLine(14.8f, 11.4f, 12f, 20f, stroke)
                paint.color = Palette.fade(palette.onSurface, alpha)
                canvas.drawCircle(12f, 20.4f, 2.1f * (if (s.glyph == Glyph.LISTEN) 1f + 0.7f * drift.driver.level else 1f), paint)
            }
        }
        canvas.restore()
        if (s.kind == Kind.IDLE) {
            // The assistant is open and will hear you: a small live dot at the mark.
            paint.style = Paint.Style.FILL
            paint.color = Palette.fade(Palette.withAlpha(palette.surface, 1f), alpha)
            canvas.drawCircle(cx + 9.5f * dp, cy + 9.5f * dp, 4.5f * dp, paint)
            paint.color = Palette.fade(palette.ok, alpha)
            canvas.drawCircle(cx + 9.5f * dp, cy + 9.5f * dp, 3f * dp, paint)
        }
    }

    /** The countdown of a question or a plan: a ring that drains clockwise with the seconds left inside. Empty means no. */
    private fun drawRing(canvas: Canvas, s: Scene, cx: Float, cy: Float, alpha: Float, now: Long) {
        val deadline = when (val st = s.state) { is UiState.Approval -> st.deadlineAt; is UiState.Plan -> st.deadlineAt; else -> now }
        val total = max(deadline - approvalShownAt, 1L).toFloat()
        val left = ((s.state as? UiState.Approval)?.clock?.left(now) ?: (deadline - now)).coerceAtLeast(0L)
        val rr = 13 * dp
        stroke.strokeWidth = 2f * dp
        stroke.color = Palette.withAlpha(palette.warn, 0.22f * alpha)
        canvas.drawCircle(cx, cy, rr, stroke)
        stroke.color = Palette.fade(palette.warn, alpha)
        tmp.set(cx - rr, cy - rr, cx + rr, cy + rr)
        canvas.drawArc(tmp, -90f, -360f * (left / total).coerceIn(0f, 1f), false, stroke)
        ringPaint.textSize = 12f * dp * min(resources.configuration.fontScale, 1.15f)
        ringPaint.color = Palette.fade(palette.onSurface, alpha)
        // Centred on the digits' own ink, so 20, 11 and 1 all sit in the middle.
        val digits = ceil(left / 1000f).toInt().toString()
        ringPaint.getTextBounds(digits, 0, digits.length, ink)
        canvas.drawText(digits, cx, cy - ink.exactCenterY(), ringPaint)
    }

    companion object {
        const val H_DP = 48f
        const val TOP_GAP_DP = 4f
        const val PAD_DP = 6f
        const val CONTROL_DP = 36f
        const val MARK_CX_DP = 24f
        const val TEXT_X_DP = 52f
        const val ROW_DP = 56f
        const val BUTTON_H_DP = 48f
        const val MARK_DP = 25f
        const val HEARD_MS = 800L
        const val CHIP_MS = 1800L
        const val STALL_MS = 10_000L
        private val VERBS = setOf("send", "delete", "pay", "buy", "post", "share", "call", "install", "uninstall", "change", "remove", "submit", "order", "book", "reply", "reset", "erase", "transfer", "accept", "publish")
        /** The first word of a button that sends a message. */
        private val SENDS = setOf("send", "reply")
        /** A longer text scrolls (a question) or ends with "…" (a plan). */
        const val CARD_LINES = 8
        const val HINT_H_DP = 22f
        const val IDLE_W_DP = 104f
        const val SETTLE_MS = 500L
        /** The result text TaskRunner publishes after the user's Stop. */
        const val STOPPED = "Stopped."
        /** How the core begins its words for a task that ran but whose end it could not check. */
        private const val UNSURE = "I think this is done, but I could not confirm it."
        const val ID_BODY = 0
        const val ID_CONTROL = 1
        const val ID_NO = 2
        const val ID_YES = 3
        private val MEDIUM: Typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        private val REGULAR: Typeface = Typeface.create("sans-serif", Typeface.NORMAL)
    }
}
