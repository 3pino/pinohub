package dev.pinohub.hub.display

import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * The refresh rate the screen is asked for while it shows the extra screen: the Hz of the use, which the PC says
 * (`CONFIG`), so the PC's monitor, the pictures and this screen have one number. A higher one costs battery; the
 * device is on the PC's USB while it is used.
 */
object DisplayRefresh {
    /**
     * Which of [rates] (Hz) to ask for: the nearest to [wanted], the faster of two as near. -1: there are none.
     */
    fun choose(rates: List<Float>, wanted: Int): Int =
        rates.indices.minWithOrNull(
            compareBy<Int> { abs(rates[it].roundToInt() - wanted) }.thenByDescending { rates[it] },
        ) ?: -1

    /** Which of [rates] is the fastest (the PC's measurement compares it). -1: there are none. */
    fun fastest(rates: List<Float>): Int = rates.indices.maxByOrNull { rates[it] } ?: -1

    /** Whether one of [rates] is [wanted] or faster. */
    fun shows(rates: List<Float>, wanted: Int): Boolean = rates.any { it.roundToInt() >= wanted }
}
