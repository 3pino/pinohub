package dev.pinohub.hub.push

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ConnectionLogTest {
    private val log = ConnectionLog()
    private val unreachable = "サーバーに接続できません（timeout）"

    @Test
    fun theSameFailureOnEveryRetryIsWrittenOnceAndCounted() {
        val written = (1..37).mapNotNull { log.lost(unreachable, wasConnected = false) }
        assertEquals(listOf("connection lost: $unreachable"), written)
        assertEquals("connected as someone, failed attempts before: 37", log.connected("someone"))
        // The end of a connection that worked is written, for the same reason too; it is not a failed attempt
        assertEquals("connection lost: $unreachable", log.lost(unreachable, wasConnected = true))
        assertEquals("connected as someone", log.connected("someone"))
    }

    @Test
    fun aNewReasonIsWritten() {
        assertEquals("connection lost: $unreachable", log.lost(unreachable, wasConnected = true))
        assertNull(log.lost(unreachable, wasConnected = false))
        val refused = "サーバーに接続できません（HTTP 502）"
        assertEquals("connection lost: $refused", log.lost(refused, wasConnected = false))
        assertEquals("connection lost: $unreachable", log.lost(unreachable, wasConnected = false))
        assertEquals("connected as someone, failed attempts before: 3", log.connected("someone"))
    }

    @Test
    fun anotherPortOrSessionAddressIsTheSameReason() {
        val first = "failed to connect to /127.0.0.1 (port 1081) from /127.0.0.1 (port 41000) after 15000ms"
        assertEquals("connection lost: $first", log.lost(first, wasConnected = false))
        assertNull(log.lost(first.replace("41000", "41002"), wasConnected = false))
        val tls = "Read error: ssl=0xb400007a1b4c7e00: I/O error during system call"
        assertEquals("connection lost: $tls", log.lost(tls, wasConnected = false))
        assertNull(log.lost(tls.replace("b400007a1b4c7e00", "b400007a2222aa00"), wasConnected = false))
    }

    @Test
    fun aNewStartWritesItsFirstFailureAgain() {
        log.lost(unreachable, wasConnected = false)
        log.reset()
        assertEquals("connection lost: $unreachable", log.lost(unreachable, wasConnected = false))
        assertEquals("connected as someone, failed attempts before: 1", log.connected("someone"))
    }
}
