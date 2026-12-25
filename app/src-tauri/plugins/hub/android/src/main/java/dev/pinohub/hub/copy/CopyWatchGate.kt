package dev.pinohub.hub.copy

/**
 * Serializes reader ownership. The caller holds the watcher lock and releases ownership after closing the reader.
 *
 * A reader that ended by itself is started again by a later [update], after a wait that doubles while readers keep
 * ending at once. Nothing here retries on its own: the caller calls [update] on rare events.
 * Times are `SystemClock.elapsedRealtime()`.
 */
internal class CopyWatchGate {
    enum class Action { NONE, START, STOP }

    private var occupied = false
    private var pendingStart = false
    private var startedAtMs = 0L
    private var shortRuns = 0
    private var notBeforeMs = 0L
    var accepting = false
        private set

    /** How long the next start is held back after the last reader that ended by itself. */
    var waitMs = 0L
        private set

    fun update(wanted: Boolean, hasOverlay: Boolean, shizukuReady: Boolean, nowMs: Long): Action {
        if (!wanted || !hasOverlay || !shizukuReady) {
            pendingStart = false
            // Turned off, or a permission or Shizuku is gone: once they are back, start at once
            shortRuns = 0
            waitMs = 0
            notBeforeMs = 0
            if (!accepting) return Action.NONE
            accepting = false
            return Action.STOP
        }
        if (occupied) {
            pendingStart = !accepting
            return Action.NONE
        }
        if (nowMs < notBeforeMs) return Action.NONE
        occupied = true
        accepting = true
        startedAtMs = nowMs
        return Action.START
    }

    /** The reader is closed. Returns true if a fresh start was requested while it was closing. No retry on EOF. */
    fun closed(nowMs: Long): Boolean {
        // Still accepting: nothing asked it to stop, so it ended by itself (or could not start)
        if (accepting) {
            shortRuns = if (nowMs - startedAtMs < SHORT_RUN_MS) shortRuns + 1 else 0
            waitMs = if (shortRuns == 0) 0 else minOf(SHORT_RUN_MS shl minOf(shortRuns - 1, 6), MAX_WAIT_MS)
            notBeforeMs = nowMs + waitMs
        }
        occupied = false
        accepting = false
        return pendingStart.also { pendingStart = false }
    }

    companion object {
        /** A reader that lasted less than this counts as one that ended at once. */
        const val SHORT_RUN_MS = 60_000L
        const val MAX_WAIT_MS = 3_600_000L
    }
}
