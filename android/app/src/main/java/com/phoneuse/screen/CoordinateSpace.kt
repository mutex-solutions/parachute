// SPDX-License-Identifier: MIT
// Origin: OpenPhoneUse (https://github.com/joungminsung/OpenPhoneUse), commit 1230431,
// app/src/main/java/com/phoneuse/screen/CoordinateSpace.kt. Copyright (c) 2026 joungminsung.
package com.phoneuse.screen

import kotlin.math.roundToInt

/** How a model names a point on a screenshot (see model/VisionProfile.kt for which model uses which). */
enum class CoordinateFormat {
    /** Pixels of the image it was sent. */
    IMAGE_PIXELS,

    /** 0 to 1000 across the image's width and, separately, its height. */
    NORMALIZED_1000,
}

data class ImageSize(val width: Int, val height: Int)

/**
 * The largest image to send so that the provider does not resize it again: a second, unseen resize would shift every
 * pixel coordinate. [patch] is the side of one image token, [maxPatches] how many an image may use.
 */
data class ImageLimits(
    val maxEdge: Int = APP_EDGE,
    val maxShortEdge: Int = Int.MAX_VALUE,
    val maxPatches: Int = Int.MAX_VALUE,
    val patch: Int = 28,
) {
    /** [width] x [height] scaled down, keeping its shape, until it is inside every limit; never enlarged. */
    fun fit(width: Int, height: Int): ImageSize {
        val long = maxOf(width, height)
        val short = minOf(width, height)
        var edge = minOf(long, maxEdge)
        while (edge > 1) {
            val other = (short.toLong() * edge / long).toInt().coerceAtLeast(1)
            if (other <= maxShortEdge && patches(edge) * patches(other) <= maxPatches) {
                return if (width >= height) ImageSize(edge, other) else ImageSize(other, edge)
            }
            edge--
        }
        return ImageSize(1, 1)
    }

    private fun patches(px: Int): Long = ((px + patch - 1) / patch).toLong()

    companion object {
        /** The app's own cap: enough to read a phone screen, small enough to send with every step. */
        const val APP_EDGE = 1280

        val NONE = ImageLimits(maxEdge = Int.MAX_VALUE)
    }
}

/** A coordinate outside the image; the message tells the model the valid range. */
class CoordinateRangeException(message: String) : IllegalArgumentException(message)

/**
 * The one place where a model's coordinates become display pixels and back. Bound to one observation: [image] is the
 * size of the exact image sent for it (or the size it would have had, when no image is sent) and [display] the display
 * it shows. Everything the model reads or writes is in this space; everything inside the app is display pixels.
 */
data class CoordinateSpace(val format: CoordinateFormat, val image: ImageSize, val display: ImageSize) {
    fun xToDisplay(x: Int, name: String = "x"): Int = toDisplay(x, name, image.width, display.width)
    fun yToDisplay(y: Int, name: String = "y"): Int = toDisplay(y, name, image.height, display.height)
    fun xFromDisplay(x: Int): Int = fromDisplay(x, image.width, display.width)
    fun yFromDisplay(y: Int): Int = fromDisplay(y, image.height, display.height)

    /** A horizontal distance in display pixels; a positive one never becomes 0. */
    fun spanToDisplay(span: Int): Int {
        val whole = if (format == CoordinateFormat.IMAGE_PIXELS) image.width else SCALE
        return (span.toLong() * display.width / whole).coerceIn(1, Int.MAX_VALUE.toLong()).toInt()
    }

    private fun toDisplay(v: Int, name: String, image: Int, display: Int): Int {
        val max = if (format == CoordinateFormat.IMAGE_PIXELS) image - 1 else SCALE
        if (v !in 0..max) throw CoordinateRangeException("$name=$v is outside the screenshot; $name goes from 0 to $max")
        // A pixel stands for its middle, so scaling up does not drift to the top left.
        val d = if (format == CoordinateFormat.IMAGE_PIXELS) ((v + 0.5) * display / image).toInt()
            else (v.toDouble() * display / SCALE).roundToInt()
        return d.coerceIn(0, display - 1)
    }

    private fun fromDisplay(d: Int, image: Int, display: Int): Int =
        if (format == CoordinateFormat.IMAGE_PIXELS) ((d + 0.5) * image / display).toInt().coerceIn(0, image - 1)
        else (d.toDouble() * SCALE / display).roundToInt().coerceIn(0, SCALE)

    /** The screen header's note on size and valid range. */
    fun describe(): String =
        if (format == CoordinateFormat.IMAGE_PIXELS) {
            "screen ${image.width}x${image.height} px (x 0-${image.width - 1}, y 0-${image.height - 1})"
        } else {
            "screen coordinates 0-$SCALE (x from the left, y from the top; not pixels)"
        }

    companion object {
        const val SCALE = 1000

        /** Independent of the image and the display's size; a saved route keeps its swipes like this. */
        fun normalized(screen: CompressedScreen): CoordinateSpace = ImageSize(screen.displayWidth, screen.displayHeight)
            .let { CoordinateSpace(CoordinateFormat.NORMALIZED_1000, it, it) }
    }
}
