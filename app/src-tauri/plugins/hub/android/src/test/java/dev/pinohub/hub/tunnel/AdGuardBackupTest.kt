package dev.pinohub.hub.tunnel

import org.json.JSONObject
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
    fun partialExportIsUnknown() {
        val a = AdGuardBackup.analyze(
            mapOf(AdGuardBackup.HTTPS to JSONObject("""{"HttpsFilteringEnabled":null}""")),
            pkg, 1081,
        )
        assertFalse(a.needsFix)
        assertTrue(a.items.none { it.level == Checks.Level.BAD })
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
