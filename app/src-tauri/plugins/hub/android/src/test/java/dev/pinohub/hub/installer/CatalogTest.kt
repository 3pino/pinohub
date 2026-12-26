package dev.pinohub.hub.installer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CatalogTest {
    private val disnans = Catalog.byId("disnans")!!

    @Test
    fun downloadUrlFollowsTheSharedAssetName() {
        assertEquals(
            "https://github.com/3pino/disnans/releases/download/v0.2.88/disnans_0.2.88_android-arm64.apk",
            disnans.downloadUrl("v0.2.88"),
        )
    }

    @Test
    fun tagFromTheLatestRedirect() {
        assertEquals("v0.2.88", Catalog.tagFromLatestRedirect("3pino/disnans", "https://github.com/3pino/disnans/releases/tag/v0.2.88"))
        // Another repository, a page that is not a tag, or nothing at all
        assertNull(Catalog.tagFromLatestRedirect("3pino/disnans", "https://github.com/evil/disnans/releases/tag/v0.2.88"))
        assertNull(Catalog.tagFromLatestRedirect("3pino/disnans", "https://github.com/3pino/disnans/releases"))
        assertNull(Catalog.tagFromLatestRedirect("3pino/disnans", "https://github.com/3pino/disnans/releases/tag/../../x"))
        assertNull(Catalog.tagFromLatestRedirect("3pino/disnans", null))
    }

    @Test
    fun compareVersions() {
        assertTrue(Catalog.compareVersions("0.2.10", "0.2.9") > 0)
        assertTrue(Catalog.compareVersions("v1.0.0", "1.0.0") == 0)
        assertTrue(Catalog.compareVersions("1.0", "1.0.0") == 0)
        assertTrue(Catalog.compareVersions("1.0.0-beta", "1.0.0") < 0)
        assertTrue(Catalog.compareVersions("0.3.0", "0.10.0") < 0)
        assertTrue(Catalog.compareVersions("0.2.0-beta.10", "0.2.0-beta.9") > 0)
        assertTrue(Catalog.compareVersions("0.2.0-beta.1", "0.2.0-beta") > 0)
        assertTrue(Catalog.compareVersions("0.2.0-alpha.1", "0.2.0-beta.1") < 0)
        assertTrue(Catalog.compareVersions("0.2.0-1", "0.2.0-beta") < 0)
        assertTrue(Catalog.compareVersions("0.2.0-beta.1", "0.1.9") > 0)
    }

    @Test
    fun tagsFromAtom() {
        val atom = """
            <feed><entry><link rel="alternate" type="text/html" href="https://github.com/3pino/pinohub/releases/tag/v0.2.0-beta.1"/></entry>
            <entry><link rel="alternate" type="text/html" href="https://github.com/3pino/pinohub/releases/tag/v0.1.11"/></entry>
            <entry><link rel="alternate" type="text/html" href="https://github.com/3pino/pinohub/releases/tag/core-2"/></entry>
            <entry><link rel="alternate" type="text/html" href="https://github.com/other/repo/releases/tag/v9.0.0"/></entry></feed>
        """.trimIndent()
        assertEquals(listOf("v0.2.0-beta.1", "v0.1.11"), Catalog.tagsFromAtom("3pino/pinohub", atom))
    }

    @Test
    fun pinnedCertsAreNormalizedSha256() {
        for (e in Catalog.ENTRIES) {
            assertEquals(e.id, 64, e.certSha256.length)
            assertEquals(e.id, Catalog.normalizeCert(e.certSha256), e.certSha256)
        }
        assertEquals("ab01", Catalog.normalizeCert("AB:01"))
    }

    @Test
    fun idsAndPackagesAreUnique() {
        assertEquals(Catalog.ENTRIES.size, Catalog.ENTRIES.map { it.id }.toSet().size)
        assertEquals(Catalog.ENTRIES.size, Catalog.ENTRIES.map { it.pkg }.toSet().size)
    }

    @Test
    fun betaOnlyEntriesAppearOnlyWhenBetaEnabled() {
        assertTrue(Catalog.entries(false).none { it.betaOnly })
        assertEquals(Catalog.ENTRIES, Catalog.entries(true))
        assertTrue(Catalog.entries(false).any { it.id == "widfull" })
    }
}
