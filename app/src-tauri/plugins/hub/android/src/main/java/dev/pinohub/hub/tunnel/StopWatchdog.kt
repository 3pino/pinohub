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

    /** Where every thread of this process is, one block each (for the log and the report). */
    fun threadDump(): String {
        val sb = StringBuilder()
        for ((thread, frames) in Thread.getAllStackTraces().entries.sortedBy { it.key.name }) {
            sb.append("\"${thread.name}\" ${thread.state}\n")
            frames.take(14).forEach { sb.append("    at $it\n") }
        }
        return sb.toString().trimEnd()
    }
}
