package dev.pinohub.hub.link

import dev.pinohub.hub.link.ServerFinder.Device
import dev.pinohub.hub.link.ServerFinder.Found
import dev.pinohub.hub.link.ServerFinder.Health
import dev.pinohub.hub.link.ServerFinder.Kind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ServerFinderTest {
    @Test
    fun aServerWithPinohubIsReady() {
        // The shape of pino-works-server's /api/health (v0.2.0 and later)
        assertEquals(
            Health(Kind.READY, "0.3.0"),
            ServerFinder.classify("""{"ok":true,"version":"0.3.0","apps":{"disnans":true,"offsave":true,"pinohub":true}}"""),
        )
    }

    @Test
    fun aServerWithoutPinohubIsOld() {
        assertEquals(
            Health(Kind.OLD, "0.1.0"),
            ServerFinder.classify("""{"ok":true,"version":"0.1.0","apps":{"disnans":true,"offsave":true}}"""),
        )
    }

    @Test
    fun aServerWhoseDatabaseIsDownIsNotReady() {
        assertEquals(
            Health(Kind.DOWN, "0.3.0"),
            ServerFinder.classify("""{"ok":false,"version":"0.3.0","apps":{"disnans":true,"offsave":true,"pinohub":false}}"""),
        )
    }

    @Test
    fun otherThingsThatAnswerAreIgnored() {
        assertNull(ServerFinder.classify("""{"ok":true}"""))
        assertNull(ServerFinder.classify("""{"apps":{"other":true}}"""))
        assertNull(ServerFinder.classify("<html></html>"))
        assertNull(ServerFinder.classify(""))
        assertNull(ServerFinder.classify("[1]"))
    }

    @Test
    fun addresses() {
        assertEquals("http://100.64.0.1:8100", ServerFinder.address("100.64.0.1", 8100))
        assertEquals("http://[fd7a:115c::1]:9000", ServerFinder.address("fd7a:115c::1", 9000))
    }

    @Test
    fun portsInOrderWithoutRepeats() {
        assertEquals(listOf(8100), ServerFinder.ports(null, ""))
        assertEquals(listOf(9000, 8100), ServerFinder.ports(9000, ""))
        assertEquals(listOf(8200, 8100), ServerFinder.ports(null, "http://100.1.2.3:8200"))
        assertEquals(listOf(9000, 8200, 8100), ServerFinder.ports(9000, "http://x:8200"))
        assertEquals(listOf(8100), ServerFinder.ports(8100, "http://x:8100"))
        // An address without a port, or a typed port out of range, adds nothing
        assertEquals(listOf(8100), ServerFinder.ports(70000, "https://x.ts.net"))
        assertEquals(listOf(8100), ServerFinder.ports(0, "garbage"))
    }

    @Test
    fun candidatesEndWithTheDeviceNameOverHttps() {
        val d = Device("box", "100.64.0.2", "box.tail1.ts.net")
        assertEquals(
            listOf("http://100.64.0.2:9000", "http://100.64.0.2:8100", "https://box.tail1.ts.net"),
            ServerFinder.candidates(d, listOf(9000, 8100)),
        )
        assertEquals(
            listOf("http://100.64.0.2:8100"),
            ServerFinder.candidates(Device("box", "100.64.0.2"), listOf(8100)),
        )
    }

    @Test
    fun readyFirstThenByName() {
        val sorted = ServerFinder.sort(
            listOf(
                Found("zeta", "http://z:8100", Kind.READY),
                Found("alpha", "http://a:8100", Kind.OLD),
                Found("Beta", "http://b:8100", Kind.READY),
            ),
        )
        assertEquals(listOf("Beta", "zeta", "alpha"), sorted.map { it.name })
    }
}
