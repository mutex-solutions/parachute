// SPDX-License-Identifier: MIT
// Origin: OpenPhoneUse (https://github.com/joungminsung/OpenPhoneUse), commit 1230431,
// app/src/main/java/com/phoneuse/service/PhoneUseAccessibilityService.kt. Copyright (c) 2026 joungminsung.
// Changed by Parachute: rewritten; it keeps the members the copied files use.
package com.phoneuse.service

import android.accessibilityservice.AccessibilityService
import android.content.Intent
import android.graphics.Rect
import android.os.SystemClock
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityWindowInfo

/**
 * Slim version of OpenPhoneUse's service (service/PhoneUseAccessibilityService.kt:33-166, MIT, (c) 2026
 * joungminsung): the overlay, debug receiver and routine watcher are removed. It keeps the class name and the
 * members the vendored controller and tree reader use ([idleWaiter], [instance]). Parachute adds the host
 * socket, which lives exactly as long as the service is bound.
 */
class PhoneUseAccessibilityService : AccessibilityService() {
    val idleWaiter = IdleWaiter { SystemClock.uptimeMillis() }
    val controller = AccessibilityDeviceController(this)
    private var hostSocket: dev.parachute.android.HostSocket? = null

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        refreshIgnoredWindows()
        hostSocket?.stop()
        hostSocket = dev.parachute.android.HostSocket(dev.parachute.android.AndroidHost.shared).also { it.start() }
        // Parachute's pill, edge glow and tap marks are windows of this service.
        dev.parachute.android.ui.Overlay.attach(this)
        // The welcome steps wait for this: they come back to the front by themselves (Parachute's addition).
        onConnected?.let { hook -> onConnected = null; runCatching { hook(this) } }
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        val e = event ?: return
        val type = e.eventType
        // A pane of the system UI appeared (the shade, quick settings): told to the overlay at once, a quarter of a
        // second before the window list shows it (Parachute's addition).
        if (type == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED && e.packageName == "com.android.systemui" &&
            e.contentChangeTypes and AccessibilityEvent.CONTENT_CHANGE_TYPE_PANE_APPEARED != 0
        ) dev.parachute.android.ui.Overlay.onSystemPane()
        if (type == AccessibilityEvent.TYPE_WINDOWS_CHANGED || type == AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED) {
            refreshIgnoredWindows()
        }
        idleWaiter.onEvent(e.packageName, type, e.windowId, e.className)
    }

    /** Keyboard, overlays and small system bars never count as "the screen changed". */
    private fun refreshIgnoredWindows() {
        val ws = try { windows } catch (_: RuntimeException) { return }
        dev.parachute.android.ui.Overlay.onWindows(this, ws)
        val m = resources.displayMetrics
        val screenArea = m.widthPixels.toLong() * m.heightPixels
        val r = Rect()
        val ignored = HashSet<Int>()
        for (w in ws) {
            val noise = when (w.type) {
                AccessibilityWindowInfo.TYPE_INPUT_METHOD,
                AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY,
                AccessibilityWindowInfo.TYPE_MAGNIFICATION_OVERLAY,
                AccessibilityWindowInfo.TYPE_SPLIT_SCREEN_DIVIDER -> true
                AccessibilityWindowInfo.TYPE_SYSTEM -> {
                    w.getBoundsInScreen(r)
                    r.width().toLong() * r.height() * 4 < screenArea
                }
                else -> false
            }
            if (noise) ignored.add(w.id)
        }
        idleWaiter.ignoredWindows = ignored
    }

    override fun onInterrupt() = Unit

    private fun stopHostSocket() {
        hostSocket?.stop()
        hostSocket = null
        dev.parachute.android.ui.Overlay.detach(this)
    }

    override fun onUnbind(intent: Intent?): Boolean {
        stopHostSocket()
        gone()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        stopHostSocket()
        gone()
        super.onDestroy()
    }

    /** Without this service there is no pill and no Stop on it: nothing may go on listening or acting (Parachute's addition). */
    private fun gone() {
        if (instance !== this) return
        instance = null
        dev.parachute.android.assist.AssistantService.accessibilityLost()
    }

    companion object {
        @Volatile
        var instance: PhoneUseAccessibilityService? = null
            private set

        /** Called once, on the main thread, the next time the service is switched on. */
        @Volatile
        var onConnected: ((PhoneUseAccessibilityService) -> Unit)? = null
    }
}
