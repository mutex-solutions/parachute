// SPDX-License-Identifier: MIT
// Origin: OpenPhoneUse (https://github.com/joungminsung/OpenPhoneUse), commit 1230431,
// app/src/main/java/com/phoneuse/agent/DeviceController.kt. Copyright (c) 2026 joungminsung.
package com.phoneuse.agent

import com.phoneuse.screen.Bounds
import com.phoneuse.screen.ImageLimits
import com.phoneuse.screen.ImageSize
import com.phoneuse.screen.ScreenSnapshot
import com.phoneuse.screen.UiNode

enum class GlobalAction { BACK, HOME, RECENTS, NOTIFICATIONS, QUICK_SETTINGS }

/**
 * What the action before a settle was: [ACTION] a touch, key or text (short settle); [APP] an app was opened
 * (a cold start can sit on a quiet splash screen, so it waits longer); [LINK] a link or intent was opened (waits
 * like [APP], but gives up sooner when nothing happens).
 */
enum class SettleKind { ACTION, APP, LINK }

/** A JPEG and its own size in pixels: what the model's coordinates refer to (see CoordinateSpace). */
class Screenshot(val jpeg: ByteArray, val size: ImageSize)

data class AppInfo(val packageName: String, val label: String)

class ServiceUnavailableException : Exception("accessibility service unavailable")

/** An action waited while the user used voice input, so the screen it was aimed at may be gone. */
class ScreenInterruptedException : Exception("screen changed during voice input")

interface DeviceController {
    suspend fun snapshot(): ScreenSnapshot

    /** A separate observation for evidence. Do not reuse the preceding settle sample. */
    suspend fun confirmationSnapshot(): ScreenSnapshot = snapshot()

    /** Drop stale platform nodes before re-observing a missing, model-named target. No UI action. */
    suspend fun invalidateNodes() {}

    /** A hint for invalidating in-flight inference only. Must never be used to authorize a gesture. */
    suspend fun preview(areas: List<Bounds>): ScreenSnapshot = snapshot()
    /** The screen scaled to fit [limits]; null on a secure screen. */
    suspend fun screenshot(limits: ImageLimits = ImageLimits()): Screenshot?
    /** Whether Android permits a capture now. A probe needs no copy of the image. */
    suspend fun canCaptureScreen(): Boolean = screenshot() != null

    suspend fun tap(x: Int, y: Int): Boolean
    suspend fun longPress(x: Int, y: Int): Boolean

    /**
     * [count] quick taps at (x, y) that the app reads as one double (or triple) tap. Separate [tap] calls are
     * too far apart for that, so a real device sends them as one gesture.
     */
    suspend fun multiTap(x: Int, y: Int, count: Int): Boolean {
        repeat(count) { if (!tap(x, y)) return false }
        return true
    }

    /**
     * Clicks [node] (or its nearest clickable parent) as an accessibility action, with no touch: it works under the
     * overlay that blocks the user's touches, so nothing has to be lifted. False when it cannot; tap instead.
     */
    suspend fun click(node: UiNode, long: Boolean = false): Boolean = false
    /** Exact, freshly rebound plan target. A successful click must never be retried as a touch. */
    suspend fun clickMenu(node: UiNode): Boolean = click(node)
    suspend fun swipe(x1: Int, y1: Int, x2: Int, y2: Int, durationMs: Long = 300): Boolean

    /** Two fingers around (x, y): spreading apart when [zoomIn] (a map or photo grows), closing in otherwise. */
    suspend fun pinch(x: Int, y: Int, zoomIn: Boolean, durationMs: Long = 400): Boolean = false
    /** Fit both contacts on the live display before their actual starting points are checked. */
    fun planRotate(x: Int, y: Int, degrees: Int, spreadPx: Int? = null): TwoFingerGesture? = null
    fun planTwoFingerSwipe(x1: Int, y1: Int, x2: Int, y2: Int): TwoFingerGesture? = null
    suspend fun executeTwoFinger(plan: TwoFingerGesture, durationMs: Long): Boolean = false
    suspend fun setText(node: UiNode, text: String): Boolean
    suspend fun imeEnter(node: UiNode): Boolean

    /** direction: "up"|"down"|"left"|"right". A null node swipes across the screen center. */
    suspend fun scroll(node: UiNode?, direction: String): Boolean
    suspend fun globalAction(action: GlobalAction): Boolean
    /** [fresh] starts the app over at its start screen instead of resuming wherever it was last left. */
    suspend fun launchApp(packageName: String, fresh: Boolean = false): Boolean
    /** Resolve a system-owned settings activity without opening an arbitrary URI. */
    suspend fun panelPackage(action: String): String? = null
    suspend fun openPanel(action: String, pkg: String): Boolean = false
    suspend fun openUri(uri: String): Boolean
    suspend fun installedApps(): List<AppInfo>
    suspend fun waitForIdle(timeoutMs: Long = 3000)

    /** Whether the phone is playing sound or in a call right now: a run's result can be that the user stays with it. */
    fun playingOrInCall(): Boolean = false

    /**
     * After an action: waits until the UI settles (first UI event, then a short quiet or a stable tree; capped).
     * [baseline] is the compressed text of the screen the action was aimed at, or null; [kind] what the action
     * was. Returns how the wait ended, for the step timing log.
     */
    suspend fun settleAfterAction(baseline: String?, kind: SettleKind = SettleKind.ACTION): String {
        waitForIdle()
        return "idle"
    }

    /**
     * A shorter settle for a speculative step: it returns at the first quiet point and reports how long the full
     * settle could still have lasted, so the loop can keep watching the screen while the model thinks (see
     * [ScreenWatch]). The default waits the full settle and leaves nothing to watch.
     */
    suspend fun settleQuick(baseline: String?, kind: SettleKind = SettleKind.ACTION): QuickSettle =
        QuickSettle(settleAfterAction(baseline, kind), 0)

    /** A version of the filtered accessibility event stream, with polling for devices lacking events. */
    fun screenRevision(): Long = 0L
    suspend fun awaitScreenChange(since: Long, maxMs: Long) = kotlinx.coroutines.delay(maxMs)

    /** The hash of the screen text the model would see now, read without waiting; null when unknown. */
    suspend fun screenHash(): Int? = null

    /** Times the user took the screen over (dock voice input); a change means element indices are stale. */
    fun interruptions(): Int = 0
}
