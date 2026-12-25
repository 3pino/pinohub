package dev.pinohub.hub.push

/**
 * The log's lines about the course of the push connection (development/push.md). A loss is written when it ends a
 * connection that worked or when its reason changes, not on every retry (as the PC does, server/link.rs); the next
 * connection says how many attempts failed. Used under [PushClient]'s lock.
 */
internal class ConnectionLog {
    private var written: String? = null
    private var failed = 0

    /** A new start: its first loss is written again. */
    fun reset() {
        written = null
        failed = 0
    }

    /** The line for a connection that ended ([wasConnected]) or an attempt that failed; null when it is written already. */
    fun lost(why: String, wasConnected: Boolean): String? {
        if (!wasConnected) failed++
        val reason = why.replace(VARIES, "")
        if (!wasConnected && reason == written) return null
        written = reason
        return "connection lost: $why"
    }

    fun connected(login: String): String {
        val line = if (failed == 0) "connected as $login" else "connected as $login, failed attempts before: $failed"
        failed = 0
        return line
    }

    private companion object {
        /** What differs between two of the same failure: a port in its message, the address of a TLS session. */
        val VARIES = Regex("\\(port \\d+\\)|ssl=0x[0-9a-fA-F]+")
    }
}
