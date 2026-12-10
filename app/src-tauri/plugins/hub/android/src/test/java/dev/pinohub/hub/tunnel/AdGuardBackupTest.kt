package dev.pinohub.hub.tunnel

import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.zip.CRC32
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AdGuardBackupTest {
    private val pkg = "dev.pinohub.app"

    // Trimmed from a real AdGuard 4.16 export, with everything wrong.
    private fun wrong() = mapOf(
        AdGuardBackup.FILTERING to JSONObject("""{"TrafficFilteringPermissionsList":{"org.mozilla.firefox":null,"dev.pinohub.app":null}}"""),
        AdGuardBackup.PROXY to JSONObject(
            """{"OutboundProxyEnabled":true,"SelectedProxyId":1,"OutboundProxiesList":[{"id":1,"name":"adguardvpn","settings":{"proxyHost":"127.0.0.1","proxyPort":1080,"proxyMode":"SOCKS5"}}]}""",
        ),
        AdGuardBackup.PROTECTION to JSONObject("""{"ExcludedIPv4Routes":"// Reserved subnets\n10.0.0.0/8\n100.64.0.0/10\n192.168.0.0/16"}"""),
        AdGuardBackup.HTTPS to JSONObject("""{"HttpsFilteringEnabled":true}"""),
        AdGuardBackup.INTEGRATION to JSONObject("""{"IntegrationEnabled":true}"""),
        AdGuardBackup.AUTOMATION to JSONObject("""{"AutomationEnabled":true,"AutomationPinCode":"1234"}"""),
    )

    @Test
    fun findsWhatIsWrong() {
        val a = AdGuardBackup.analyze(wrong(), pkg, 1081)
        assertTrue(a.needsFix)
        assertEquals("1234", a.pin)
        assertEquals(5, a.items.count { it.level == Checks.Level.BAD })
    }

    @Test
    fun fixedFileIsFine() {
        val json = wrong()
        val fixed = AdGuardBackup.fix(json, pkg, 1081)
        assertEquals(5, fixed.size)
        val again = json.mapValues { (name, obj) -> fixed[name]?.let { JSONObject(it) } ?: obj }
        val a = AdGuardBackup.analyze(again, pkg, 1081)
        assertFalse(a.needsFix)
        assertTrue(a.items.all { it.level == Checks.Level.OK })
        // The existing proxy entry is kept; pinohub's is added and selected.
        val proxy = again.getValue(AdGuardBackup.PROXY)
        assertEquals(2, proxy.getJSONArray("OutboundProxiesList").length())
        assertEquals(2, proxy.getInt("SelectedProxyId"))
        assertEquals(
            "// Reserved subnets\n10.0.0.0/8\n192.168.0.0/16",
            again.getValue(AdGuardBackup.PROTECTION).getString("ExcludedIPv4Routes"),
        )
    }

    @Test
    fun missingFilesAreUnknown() {
        val a = AdGuardBackup.analyze(
            mapOf(AdGuardBackup.INTEGRATION to JSONObject("""{"IntegrationEnabled":false}""")),
            pkg, 1081,
        )
        assertFalse(a.needsFix)
        assertTrue(a.items.none { it.level == Checks.Level.BAD })
    }

    // Trimmed from the export of an AdGuard 4.16.2 that was hardly set up (password replaced).
    private fun fresh() = mapOf(
        AdGuardBackup.FILTERING to JSONObject("""{"TrafficFilteringPermissionsList":{"org.mozilla.firefox":null}}"""),
        AdGuardBackup.PROXY to JSONObject(
            """{"OutboundProxyEnabled":false,"SelectedProxyId":null,"OutboundProxyAllowToFilterDnsRequests":false,"OutboundProxiesList":[]}""",
        ),
        AdGuardBackup.PROTECTION to JSONObject("""{"ExcludedIPv4Routes":"// Reserved subnets\n0.0.0.0/8\n10.0.0.0/8\n100.64.0.0/10\n172.16.0.0/12"}"""),
        AdGuardBackup.HTTPS to JSONObject("""{"HttpsFilteringEnabled":null,"HttpsAllowListEnabled":true}"""),
        AdGuardBackup.INTEGRATION to JSONObject("""{"IntegrationEnabled":true}"""),
        AdGuardBackup.AUTOMATION to JSONObject("""{"AutomationEnabled":false,"AutomationPinCode":"abc1234"}"""),
    )

    @Test
    fun freshExportIsFixed() {
        val json = fresh()
        val a = AdGuardBackup.analyze(json, pkg, 1081)
        assertTrue(a.needsFix)
        assertEquals("abc1234", a.pin)
        assertEquals(6, a.items.count { it.level == Checks.Level.BAD })

        val fixed = AdGuardBackup.fix(json, pkg, 1081)
        assertEquals(6, fixed.size)
        val again = json.mapValues { (name, obj) -> fixed[name]?.let { JSONObject(it) } ?: obj }
        val b = AdGuardBackup.analyze(again, pkg, 1081)
        assertFalse(b.needsFix)
        assertTrue(b.items.all { it.level == Checks.Level.OK })
        val proxy = again.getValue(AdGuardBackup.PROXY)
        assertEquals(1, proxy.getInt("SelectedProxyId"))
    }

    /**
     * A zip written the way AdGuard 4.16 writes some entries: stored (not compressed), sizes and
     * CRC zero in the local header and given after the data. ZipInputStream cannot get past these.
     */
    private fun adguardLikeZip(entries: List<Pair<String, String>>): File {
        val out = ByteArrayOutputStream()
        val central = ByteArrayOutputStream()
        fun ByteArrayOutputStream.u16(v: Int) = apply { write(v and 0xff); write((v shr 8) and 0xff) }
        fun ByteArrayOutputStream.u32(v: Long) = apply { u16((v and 0xffff).toInt()); u16(((v shr 16) and 0xffff).toInt()) }
        for ((name, text) in entries) {
            val data = text.toByteArray()
            val crc = CRC32().apply { update(data) }.value
            val size = data.size.toLong()
            val offset = out.size().toLong()
            val n = name.toByteArray()
            out.u32(0x04034b50).u16(20).u16(8).u16(0).u16(0).u16(0x21).u32(0).u32(0).u32(0).u16(n.size).u16(0)
            out.write(n)
            out.write(data)
            out.u32(0x08074b50).u32(crc).u32(size).u32(size)
            central.u32(0x02014b50).u16(20).u16(20).u16(8).u16(0).u16(0).u16(0x21).u32(crc).u32(size).u32(size)
                .u16(n.size).u16(0).u16(0).u16(0).u16(0).u32(0).u32(offset)
            central.write(n)
        }
        val cdOffset = out.size().toLong()
        central.writeTo(out)
        out.u32(0x06054b50).u16(0).u16(0).u16(entries.size).u16(entries.size).u32(central.size().toLong()).u32(cdOffset).u16(0)
        return File.createTempFile("adguard", ".zip").apply {
            deleteOnExit()
            writeBytes(out.toByteArray())
        }
    }

    @Test
    fun readsAndCopiesEveryEntry() {
        val src = adguardLikeZip(
            listOf(
                "json/automation_settings.json" to """{"AutomationEnabled":false,"AutomationPinCode":"abc1234"}""",
                "json/conflict_case_settings.json" to "{}",
                AdGuardBackup.INTEGRATION to """{"IntegrationEnabled":true}""",
                "Manifest.mf" to """{"id":88,"version":"4.16.2","platform":"Android"}""",
            ),
        )
        val json = AdGuardBackup.readZip(src)
        assertEquals(setOf(AdGuardBackup.AUTOMATION, AdGuardBackup.INTEGRATION), json.keys)

        val fixed = AdGuardBackup.fix(json, pkg, 1081)
        val dest = File.createTempFile("fixed", ".zip").apply { deleteOnExit() }
        dest.outputStream().use { AdGuardBackup.writeZip(src, it, fixed) }
        ZipFile(dest).use { zip ->
            val names = zip.entries().toList().map { it.name }
            assertEquals(
                listOf("json/automation_settings.json", "json/conflict_case_settings.json", AdGuardBackup.INTEGRATION, "Manifest.mf"),
                names,
            )
            assertEquals(ZipEntry.STORED, zip.getEntry("Manifest.mf").method)
            val text = { name: String -> zip.getInputStream(zip.getEntry(name)).use { it.readBytes().toString(Charsets.UTF_8) } }
            assertEquals("""{"id":88,"version":"4.16.2","platform":"Android"}""", text("Manifest.mf"))
            assertFalse(JSONObject(text(AdGuardBackup.INTEGRATION)).getBoolean("IntegrationEnabled"))
            assertTrue(JSONObject(text(AdGuardBackup.AUTOMATION)).getBoolean("AutomationEnabled"))
        }
    }

    @Test
    fun tailnetOverlap() {
        assertTrue(AdGuardBackup.overlapsTailnet("100.64.0.0/10"))
        assertTrue(AdGuardBackup.overlapsTailnet("100.100.0.0/16"))
        assertTrue(AdGuardBackup.overlapsTailnet("64.0.0.0/2"))
        assertTrue(AdGuardBackup.overlapsTailnet("100.90.0.173"))
        assertFalse(AdGuardBackup.overlapsTailnet("100.128.0.0/16"))
        assertFalse(AdGuardBackup.overlapsTailnet("10.0.0.0/8"))
        assertFalse(AdGuardBackup.overlapsTailnet("// 100.64.0.0/10"))
        assertFalse(AdGuardBackup.overlapsTailnet("185.153.237.99/24"))
    }
}
