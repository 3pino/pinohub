package dev.pinohub.hub.display

import java.util.TreeMap

/**
 * How long the screen ran at each Hz while the picture was shown, from one look each second. The rate moves (lower
 * when nothing moves, higher for a moment when a screen opens), so one look says little.
 */
class HzTally {
    private val seconds = TreeMap<Int, Int>()
    private var looks = 0
    private var told = 0

    /** A look at the screen; how many there were so far. */
    @Synchronized
    fun add(hz: Int): Int {
        seconds[hz] = (seconds[hz] ?: 0) + 1
        return ++looks
    }

    /** The line for the logs, or null when there was no look since the last one. */
    @Synchronized
    fun line(): String? {
        if (looks == told) return null
        told = looks
        return "the screen's Hz, looked at each second: " +
            seconds.entries.joinToString(", ") { "${it.key} Hz for ${it.value} s" }
    }
}
