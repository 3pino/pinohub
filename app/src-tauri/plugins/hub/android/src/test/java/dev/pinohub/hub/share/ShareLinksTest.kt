package dev.pinohub.hub.share

import org.junit.Assert.assertEquals
import org.junit.Test

class ShareLinksTest {
    private val said = ArrayList<String>()

    private inner class Source(private val name: String) : ShareLink {
        var here = false

        override fun close() {
            said.add("$name closed")
        }

        override fun takeBack() {
            if (here) said.add("$name gave back")
            here = false
        }
    }

    private fun ShareLinks<Source>.bring(source: Source) = enter(source) { source.here = true }

    @Test
    fun two_sources_keep_their_connections_and_one_has_the_input() {
        val links = ShareLinks<Source>()
        val a = Source("a")
        val b = Source("b")
        links.add("cert-a", a)
        links.bring(a)
        links.add("cert-b", b)
        // Being there takes nothing away
        assertEquals(emptyList<String>(), said)
        links.bring(b)
        assertEquals(listOf("a gave back"), said)
        links.bring(a)
        assertEquals(listOf("a gave back", "b gave back"), said)
    }

    @Test
    fun a_new_connection_of_a_certificate_replaces_its_old_one_only() {
        val links = ShareLinks<Source>()
        val old = Source("old")
        val other = Source("other")
        val new = Source("new")
        links.add("cert-a", old)
        links.add("cert-b", other)
        links.add("cert-a", new)
        assertEquals(listOf("old closed"), said)
        // The old one ending afterwards takes nothing of the new one with it
        links.remove("cert-a", old)
        links.closeUnless { it != "cert-a" }
        assertEquals(listOf("old closed", "new closed"), said)
    }

    @Test
    fun all_are_closed_once() {
        val links = ShareLinks<Source>()
        links.add("cert-a", Source("a"))
        links.closeAll()
        links.closeAll()
        assertEquals(listOf("a closed"), said)
    }
}
