package dev.pinohub.hub.link

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SetupRequestTest {
    @Test
    fun takesTheServerOfASetupLink() {
        assertEquals("http://100.64.0.1:8100", SetupRequest.parse("pinohub", "setup", "100.64.0.1:8100"))
        assertEquals("http://s:8100", SetupRequest.parse("pinohub", "setup", "http://s:8100/"))
    }

    @Test
    fun refusesAnythingElse() {
        assertNull(SetupRequest.parse("https", "setup", "http://s:8100"))
        assertNull(SetupRequest.parse("pinohub", "other", "http://s:8100"))
        assertNull(SetupRequest.parse("pinohub", "setup", null))
        assertNull(SetupRequest.parse("pinohub", "setup", ""))
        assertNull(SetupRequest.parse("pinohub", "setup", "ftp://s"))
    }

    @Test
    fun theColumnsAreTheDocumentedOnes() {
        assertEquals(
            listOf("v", "url", "login", "state", "error", "tailnet", "server_peer", "problem", "device_id", "device_name"),
            Link.SERVER_COLUMNS.toList(),
        )
        val row = Link.Server("http://s:8100", "a@github", "connected", "", "running", "online").row()
        assertEquals(Link.SERVER_COLUMNS.size, row.size)
        assertEquals(Link.VERSION, row[0])
        assertEquals("online", row[Link.SERVER_COLUMNS.indexOf("server_peer")])
        // Added columns do not raise the version: older readers go by name
        assertEquals(1, Link.VERSION)
    }
}
