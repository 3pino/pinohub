package dev.pinohub.hub.copy

import kotlin.math.roundToInt

/** The copy button's decisions that need no Android (tested in CopyRulesTest). */
object CopyRules {
    private const val DENIAL = "Denying clipboard access to "

    /** Saved position as fractions (0..1) of the button's allowed travel range, so it survives rotation and resizes. */
    data class Position(val x: Float, val y: Float)

    /** Allowed top-left coordinates for the button on the current screen. */
    data class Bounds(val minX: Int, val minY: Int, val maxX: Int, val maxY: Int)

    /**
     * Whether a line of the system's log says the clipboard changed while [pkg] was not in front: Android's clipboard
     * service skips the change listener of an app in the background, and writes this line for it
     * (`Denying clipboard access to dev.pinohub.app, application is not in focus …`).
     */
    fun isClipChange(line: String, pkg: String): Boolean {
        val at = line.indexOf(DENIAL + pkg)
        if (at < 0) return false
        val next = line.getOrNull(at + DENIAL.length + pkg.length)
        return next == null || next == ',' || next.isWhitespace()
    }

    /**
     * The `-T` of logcat for [epochMs]: only the lines from then on (`<seconds>.<milliseconds>`), so that a change
     * from before the watch began does not count.
     */
    fun logcatSince(epochMs: Long): String = String.format(java.util.Locale.US, "%d.%03d", epochMs / 1000, epochMs % 1000)

    /**
     * The allowed top-left range for a [size]x[size] button on a [width]x[height] screen, keeping clear of the given
     * system-bar / cutout insets when the remaining area fits the button.
     */
    fun bounds(
        width: Int,
        height: Int,
        size: Int,
        insetLeft: Int = 0,
        insetTop: Int = 0,
        insetRight: Int = 0,
        insetBottom: Int = 0,
    ): Bounds {
        val (minX, maxX) = axisBounds(width, size, insetLeft, insetRight)
        val (minY, maxY) = axisBounds(height, size, insetTop, insetBottom)
        return Bounds(minX, minY, maxX, maxY)
    }

    private fun axisBounds(length: Int, size: Int, startInset: Int, endInset: Int): Pair<Int, Int> {
        val rawMin = startInset.coerceAtLeast(0)
        val rawMax = length - endInset.coerceAtLeast(0) - size
        return if (rawMax >= rawMin) rawMin to rawMax else 0 to (length - size).coerceAtLeast(0)
    }

    /** Clamps a button's top-left coordinate into [bounds]. */
    fun clamp(x: Int, y: Int, bounds: Bounds): Pair<Int, Int> =
        x.coerceIn(bounds.minX, bounds.maxX) to y.coerceIn(bounds.minY, bounds.maxY)

    /**
     * Where the button goes (its upper left): at [saved] within [bounds] when valid, otherwise at the right edge,
     * two thirds down the screen ([width] x [height]).
     */
    fun place(
        size: Int,
        margin: Int,
        width: Int,
        height: Int,
        saved: Position? = null,
        bounds: Bounds = bounds(width, height, size),
    ): Pair<Int, Int> {
        if (saved != null && saved.x.isFinite() && saved.y.isFinite()) {
            val x = bounds.minX + (saved.x.coerceIn(0f, 1f) * (bounds.maxX - bounds.minX)).roundToInt()
            val y = bounds.minY + (saved.y.coerceIn(0f, 1f) * (bounds.maxY - bounds.minY)).roundToInt()
            return clamp(x, y, bounds)
        }
        val x = width - size - margin
        val y = height * 2 / 3 - size / 2
        return clamp(x, y, bounds)
    }

    /** Converts a top-left coordinate inside [bounds] to a saved [Position], keeping [previous] if an axis has no room. */
    fun toPosition(x: Int, y: Int, bounds: Bounds, previous: Position? = null): Position {
        val fx = axisFraction(x, bounds.minX, bounds.maxX, previous?.x)
        val fy = axisFraction(y, bounds.minY, bounds.maxY, previous?.y)
        return Position(fx, fy)
    }

    private fun axisFraction(value: Int, min: Int, max: Int, previous: Float?): Float =
        if (max > min) {
            ((value - min).toFloat() / (max - min)).coerceIn(0f, 1f)
        } else {
            previous?.takeIf { it.isFinite() }?.coerceIn(0f, 1f) ?: 0f
        }

    /** Whether pointer movement from the press point exceeds [touchSlop] (so the gesture is a drag, not a tap). */
    fun isDrag(dx: Float, dy: Float, touchSlop: Int): Boolean {
        val slop = touchSlop.coerceAtLeast(0).toDouble()
        return dx.toDouble() * dx + dy.toDouble() * dy > slop * slop
    }
}
