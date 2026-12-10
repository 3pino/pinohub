package dev.pinohub.hub.tunnel

import java.text.SimpleDateFormat
import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Test

class ChecksTest {
    private val fmt = SimpleDateFormat("Z yyyy-MM-dd HH:mm:ss", Locale.US)

    private fun line(time: String, dest: String) =
        "$time INFO [1234 0ms] inbound/mixed[in]: inbound connection to $dest"

    @Test
    fun countsInboundConnectionsAndRecentOnes() {
        val log = listOf(
            line("+0900 2026-12-09 22:00:00", "example.com:443"),
            line("+0900 2026-12-09 22:10:00", "example.org:443"),
            // Our own internet test does not count.
            line("+0900 2026-12-09 22:11:00", "api.ipify.org:443"),
            "+0900 2026-12-09 22:11:30 INFO something else",
        ).joinToString("\n")
        val since = fmt.parse("+0900 2026-12-09 22:05:00")!!.time
        assertEquals(1 to 2, Checks.countInbound(log, since))
    }

    @Test
    fun emptyLog() {
        assertEquals(0 to 0, Checks.countInbound("", 0))
    }
}
