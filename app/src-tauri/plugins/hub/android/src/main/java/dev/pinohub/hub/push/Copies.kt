package dev.pinohub.hub.push

/**
 * What came to the clipboard last: the user's copies and the clips from other devices, numbered in order. A clip goes
 * on the clipboard only while no later one was numbered, so the last one stays however long each takes to read, and
 * what the user copies meanwhile is not replaced. No Android API, so it is tested on the JVM.
 */
class Copies {
    private var latest = 0L

    /** Numbers a copy of the user's, or a clip which is about to be read. */
    @Synchronized
    fun next(): Long = ++latest

    /** Runs [put] unless a later one was numbered than [number]; none is while it runs. */
    @Synchronized
    fun ifLatest(number: Long, put: () -> Unit): Boolean {
        if (number != latest) return false
        put()
        return true
    }
}
