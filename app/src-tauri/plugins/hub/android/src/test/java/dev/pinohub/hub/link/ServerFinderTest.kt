package dev.pinohub.hub.link

import dev.pinohub.hub.link.ServerFinder.Found
import dev.pinohub.hub.link.ServerFinder.Kind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ServerFinderTest {
    @Test
    fun aServerWithPinohubIsReady() {
        // The shape of pino-works-server's /api/health (v0.2.0 and later)
        assertEquals(
            Kind.READY,
            ServerFinder.classify("""{"ok":true,"version":"0.3.0","apps":{"disnans":true,"offsave":true,"pinohub":true}}"""),
        )
    }

    @Test
    fun aServerWithoutPinohubIsOld() {
        assertEquals(Kind.OLD, ServerFinder.classify("""{"ok":true,"version":"0.1.0","apps":{"disnans":true,"offsave":true}}"""))
    }

    @Test
    fun aServerWhoseDatabaseIsDownIsNotReady() {
        assertEquals(
            Kind.DOWN,
            ServerFinder.classify("""{"ok":false,"version":"0.3.0","apps":{"disnans":true,"offsave":true,"pinohub":false}}"""),
        )
    }

    @Test
    fun otherThingsOnPort8100AreIgnored() {
        assertNull(ServerFinder.classify("""{"ok":true}"""))
        assertNull(ServerFinder.classify("""{"apps":{"other":true}}"""))
        assertNull(ServerFinder.classify("<html></html>"))
        assertNull(ServerFinder.classify(""))
        assertNull(ServerFinder.classify("[1]"))
    }

    @Test
    fun addresses() {
        assertEquals("http://100.64.0.1:8100", ServerFinder.address("100.64.0.1"))
        assertEquals("http://[fd7a:115c::1]:8100", ServerFinder.address("fd7a:115c::1"))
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
