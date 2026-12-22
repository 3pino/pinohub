package dev.pinohub.hub.copy

/** Serializes reader ownership. The caller holds the watcher lock and releases ownership after closing the reader. */
internal class CopyWatchGate {
    enum class Action { NONE, START, STOP }

    private var occupied = false
    private var pendingStart = false
    var accepting = false
        private set

    fun update(wanted: Boolean, hasOverlay: Boolean, shizukuReady: Boolean): Action {
        if (!wanted || !hasOverlay || !shizukuReady) {
            pendingStart = false
            if (!accepting) return Action.NONE
            accepting = false
            return Action.STOP
        }
        if (occupied) {
            pendingStart = !accepting
            return Action.NONE
        }
        occupied = true
        accepting = true
        return Action.START
    }

    /** Returns true if a fresh start was requested while the previous reader was closing. No retry on EOF. */
    fun closed(): Boolean {
        occupied = false
        accepting = false
        return pendingStart.also { pendingStart = false }
    }
}
