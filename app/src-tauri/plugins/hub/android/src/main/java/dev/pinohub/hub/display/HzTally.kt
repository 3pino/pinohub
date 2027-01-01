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

    /** Returns how many looks there were so far. */
    @Synchronized
    fun add(hz: Int): Int {
        seconds[hz] = (seconds[hz] ?: 0) + 1
        return ++looks
    }

    /** Null when there was no look since the last line. */
    @Synchronized
    fun line(): String? {
        if (looks == told) return null
        told = looks
        return "the screen's Hz, looked at each second: " +
            seconds.entries.joinToString(", ") { "${it.key} Hz for ${it.value} s" }
    }
}
