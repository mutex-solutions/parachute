package dev.parachute.android.ui

import kotlin.math.abs
import kotlin.math.sqrt

/**
 * One value on a damped spring, stepped by hand each frame (no library). [stiffness] sets the speed and
 * [dampingRatio] the bounce: 1 = none, below 1 = a little overshoot, which is what makes the pill feel alive.
 */
class Spring(start: Float, private var stiffness: Float = 420f, private var dampingRatio: Float = 0.78f) {
    var value = start
        private set
    var target = start
    private var velocity = 0f

    val settled: Boolean get() = abs(target - value) < 0.02f && abs(velocity) < 0.02f

    /** Changes the speed and the bounce; the value goes on from where it is. */
    fun pace(stiffness: Float, dampingRatio: Float) { this.stiffness = stiffness; this.dampingRatio = dampingRatio }

    fun snap(to: Float) { value = to; target = to; velocity = 0f }

    /** Moves the value [dt] seconds on. Long frames are cut into small steps so the spring never explodes. */
    fun step(dt: Float) {
        var left = dt.coerceIn(0f, 0.064f)
        val c = 2f * dampingRatio * sqrt(stiffness)
        while (left > 0f) {
            val h = minOf(left, 0.004f)
            val a = stiffness * (target - value) - c * velocity
            velocity += a * h
            value += velocity * h
            left -= h
        }
        if (settled) snap(target)
    }
}
