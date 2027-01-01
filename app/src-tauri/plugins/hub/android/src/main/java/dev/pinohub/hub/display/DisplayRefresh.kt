package dev.pinohub.hub.display

import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * The screen is asked for the Hz of the use, which the PC says (`CONFIG`), so that the PC's monitor, the pictures and
 * this screen have one number. A higher one costs battery; the device is on the PC's USB while it is used.
 */
object DisplayRefresh {
    /** The nearest to [wanted], the faster of two as near. -1: there are none. */
    fun choose(rates: List<Float>, wanted: Int): Int =
        rates.indices.minWithOrNull(
            compareBy<Int> { abs(rates[it].roundToInt() - wanted) }.thenByDescending { rates[it] },
        ) ?: -1

    fun fastest(rates: List<Float>): Int = rates.indices.maxByOrNull { rates[it] } ?: -1

    fun shows(rates: List<Float>, wanted: Int): Boolean = rates.any { it.roundToInt() >= wanted }
}
