package dev.pinohub.hub.tunnel

/**
 * Stopping the core can hang (a call into the Go core that never returns). The screen then says
 * "stopping" forever, and the VPN interface stays up with nothing behind it, so everything that is
 * routed to it (the tailnet and its DNS) stops working. The work runs on its own thread, and the
 * caller stops waiting after a time limit.
 */
object StopWatchdog {
    /** Runs [work] and waits up to [timeoutMs]. True when it finished (even by throwing) in time. */
    fun run(timeoutMs: Long, name: String = "pinohub-stop", work: () -> Unit): Boolean {
        val thread = Thread({ runCatching(work) }, name).apply { isDaemon = true }
        thread.start()
        thread.join(timeoutMs)
        return !thread.isAlive
    }

    /**
     * Where the threads of this process are, one block each (for the log and the report). Idle
     * workers (waiting in a pool for work, waiting for a message) are only counted: they fill the
     * log (a dump of all of them took all of the report's room for the hub log) and say nothing.
     */
    fun threadDump(): String {
        val sb = StringBuilder()
        var idle = 0
        for ((thread, frames) in Thread.getAllStackTraces().entries.sortedBy { it.key.name }) {
            if (isIdle(frames)) {
                idle++
                continue
            }
            sb.append("\"${thread.name}\" ${thread.state}\n")
            frames.take(10).forEach { sb.append("    at $it\n") }
        }
        if (idle > 0) sb.append("($idle idle threads left out: waiting in a pool or a message queue)\n")
        return sb.toString().trimEnd()
    }

    private fun isIdle(frames: Array<StackTraceElement>): Boolean =
        frames.any {
            (it.className.startsWith("java.util.concurrent.ThreadPoolExecutor") && it.methodName == "getTask") ||
                (it.className == "android.os.MessageQueue" && it.methodName == "nativePollOnce")
        }
}
