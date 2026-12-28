package dev.pinohub.hub.display

import kotlin.math.roundToInt

/**
 * The refresh rate the screen is asked for while it shows the extra screen: a picture waits less for the screen at a
 * higher one. It costs battery; the device is on the PC's USB while it is used.
 */
object DisplayRefresh {
    /** The rate of the PC's virtual monitor. */
    const val WANTED_HZ = 120

    /**
     * Which of [rates] (Hz) to ask for: the slowest that reaches [WANTED_HZ], or the fastest where none does.
     * -1: there are none.
     */
    fun choose(rates: List<Float>): Int =
        rates.indices.filter { rates[it].roundToInt() >= WANTED_HZ }.minByOrNull { rates[it] } ?: fastest(rates)

    /** Which of [rates] is the fastest (the PC's measurement compares it). -1: there are none. */
    fun fastest(rates: List<Float>): Int = rates.indices.maxByOrNull { rates[it] } ?: -1
}
