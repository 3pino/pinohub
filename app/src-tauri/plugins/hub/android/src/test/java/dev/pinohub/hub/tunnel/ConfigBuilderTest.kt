package dev.pinohub.hub.tunnel

import java.io.File
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConfigBuilderTest {
    private val paths = TunnelPaths(File("/data/files"))

    private fun build(o: TunnelOptions = TunnelOptions(), model: String? = "Pixel 9a") =
        JSONObject(ConfigBuilder.build(paths, o, model))

    @Test
    fun tailnetInboundReachesLocalApps() {
        val rules = build().getJSONObject("route").getJSONArray("rules")
        // With no file of allowed nodes, the port of sharing is closed to the tailnet
        assertEquals("reject", rules.getJSONObject(2).getString("action"))
        assertEquals(27824, rules.getJSONObject(2).getJSONArray("port").getInt(0))
        val rule = rules.getJSONObject(3)
        assertEquals(ConfigBuilder.TAG_TS, rule.getJSONArray("inbound").getString(0))
        assertEquals(ConfigBuilder.TAG_DIRECT, rule.getString("outbound"))
        assertFalse(rule.has("port"))
        assertFalse(rule.has("port_range"))
        assertFalse(rule.has("network"))
    }

    @Test
    fun tailnetInboundToTheProxyIsRefusedBeforeThat() {
        for (o in listOf(TunnelOptions(), TunnelOptions(proxyPort = 2000, useAdguard = false, exitEnabled = false))) {
            val root = build(o)
            val rule = root.getJSONObject("route").getJSONArray("rules").getJSONObject(0)
            assertEquals(ConfigBuilder.TAG_TS, rule.getJSONArray("inbound").getString(0))
            assertEquals("reject", rule.getString("action"))
            val ports = rule.getJSONArray("port")
            assertEquals(1, ports.length())
            assertEquals(root.getJSONArray("inbounds").getJSONObject(0).getInt("listen_port"), ports.getInt(0))
        }
    }

    @Test
    fun tailnetUdpToTheOsAssignedPortsIsRefusedBeforeThat() {
        for (o in listOf(TunnelOptions(), TunnelOptions(useAdguard = false, exitEnabled = false))) {
            val root = JSONObject(ConfigBuilder.build(paths, o, null, localPorts = 40000..50000))
            val rule = root.getJSONObject("route").getJSONArray("rules").getJSONObject(1)
            assertEquals(ConfigBuilder.TAG_TS, rule.getJSONArray("inbound").getString(0))
            assertEquals("udp", rule.getJSONArray("network").getString(0))
            assertEquals("40000:50000", rule.getJSONArray("port_range").getString(0))
            assertEquals("reject", rule.getString("action"))
            assertFalse(rule.has("port"))
        }
    }

    @Test
    fun localPortsAreReadFromTheOs() {
        val file = File.createTempFile("ip_local_port_range", null).apply { deleteOnExit() }
        file.writeText("1024\t65535\n")
        assertEquals(1024..65535, ConfigBuilder.localPorts(file))
    }

    @Test
    fun localPortsFallBackWhenUnreadable() {
        val file = File.createTempFile("ip_local_port_range", null).apply { deleteOnExit() }
        for (text in listOf("", "32768", "a b", "60999 32768", "0 100", "1000 70000", "1 2 3")) {
            file.writeText(text)
            assertEquals(text, 32768..60999, ConfigBuilder.localPorts(file))
        }
        file.delete()
        assertEquals(32768..60999, ConfigBuilder.localPorts(file))
    }

    @Test
    fun theAllowedNodesComeBeforeTheRefusalOfTheSharePort() {
        val own = TunnelPaths(File.createTempFile("share", "").apply { delete() })
        own.shareRules.parentFile?.mkdirs()
        own.shareRules.writeText("{}")
        val route = JSONObject(ConfigBuilder.build(own, TunnelOptions(), null)).getJSONObject("route")
        val rules = route.getJSONArray("rules")
        assertEquals(ConfigBuilder.TAG_SHARE, rules.getJSONObject(2).getJSONArray("rule_set").getString(0))
        assertEquals("reject", rules.getJSONObject(3).getString("action"))
        assertEquals(own.shareRules.path, route.getJSONArray("rule_set").getJSONObject(0).getString("path"))
        own.base.parentFile?.deleteRecursively()
    }

    @Test
    fun proxyListensOnLoopbackOnly() {
        val inbound = build(TunnelOptions(proxyPort = 2000)).getJSONArray("inbounds").getJSONObject(0)
        assertEquals("127.0.0.1", inbound.getString("listen"))
        assertEquals(2000, inbound.getInt("listen_port"))
    }

    @Test
    fun exitIsFinalWhenEnabled() {
        val root = build(TunnelOptions(exitUser = "u", exitPassword = "p"))
        assertEquals(ConfigBuilder.TAG_EXIT, root.getJSONObject("route").getString("final"))
        val exit = root.getJSONArray("outbounds").getJSONObject(1)
        assertEquals("socks", exit.getString("type"))
        assertEquals("u", exit.getString("username"))
    }

    @Test
    fun noExitWhenDisabled() {
        val root = build(TunnelOptions(exitEnabled = false))
        assertEquals(ConfigBuilder.TAG_DIRECT, root.getJSONObject("route").getString("final"))
        assertEquals(1, root.getJSONArray("outbounds").length())
    }

    @Test
    fun excludedDomainsBecomeOneDirectRule() {
        val rules = build(TunnelOptions(excludedDomains = " .Example.com\n# comment\n\nexample.com\nfoo.org"))
            .getJSONObject("route").getJSONArray("rules")
        val last = rules.getJSONObject(rules.length() - 1)
        val suffixes = last.getJSONArray("domain_suffix")
        assertEquals(2, suffixes.length())
        assertEquals("example.com", suffixes.getString(0))
        assertEquals("foo.org", suffixes.getString(1))
        assertEquals(ConfigBuilder.TAG_DIRECT, last.getString("outbound"))
    }

    @Test
    fun tailscaleEndpointCarriesSettings() {
        val ts = build(TunnelOptions(authKey = "tskey-x", powerMode = "derp")).getJSONArray("endpoints").getJSONObject(0)
        assertEquals("tskey-x", ts.getString("auth_key"))
        assertEquals("derp", ts.getString("neptuel_power_mode"))
        assertEquals("pinohub-pixel-9a", ts.getString("hostname"))
        assertEquals(File("/data/files/tunnel/tailscale").path, ts.getString("state_directory"))
        assertFalse(ts.has("control_url"))
    }

    @Test
    fun appDnsLeavesThroughTheExitOverHttps() {
        val dns = build().getJSONObject("dns")
        val servers = dns.getJSONArray("servers")
        val remote = (0 until servers.length()).map { servers.getJSONObject(it) }.single { it.getString("tag") == ConfigBuilder.TAG_REMOTE_DNS }
        assertEquals("https", remote.getString("type"))
        assertEquals(ConfigBuilder.TAG_EXIT, remote.getString("detour"))
        val rules = build().getJSONObject("route").getJSONArray("rules")
        val actions = (0 until rules.length()).map { rules.getJSONObject(it).optString("action") }
        assertTrue(actions.indexOf("hijack-dns") > actions.indexOf("route"))
    }

    @Test
    fun noRemoteDnsWithoutExit() {
        val servers = build(TunnelOptions(exitEnabled = false)).getJSONObject("dns").getJSONArray("servers")
        assertEquals(2, servers.length())
    }

    @Test
    fun noTunWithAdguard() {
        assertEquals(1, build().getJSONArray("inbounds").length())
    }

    @Test
    fun ownVpnWithoutExitCarriesOnlyTheTailnet() {
        val root = build(TunnelOptions(useAdguard = false, exitEnabled = false))
        val tun = root.getJSONArray("inbounds").getJSONObject(1)
        assertEquals("tun", tun.getString("type"))
        // The system stack needs a socket of this app, which is outside the VPN: TCP through the TUN would hang
        assertEquals("gvisor", tun.getString("stack"))
        val routes = tun.getJSONArray("route_address")
        val list = (0 until routes.length()).map { routes.getString(it) }
        assertEquals(ConfigBuilder.TAILNET_CIDRS + ConfigBuilder.TUN_ROUTES, list)
        assertFalse(tun.has("exclude_package"))
        val rules = root.getJSONObject("route").getJSONArray("rules")
        val actions = (0 until rules.length()).map { rules.getJSONObject(it).optString("action") }
        assertTrue("hijack-dns" in actions)
    }

    @Test
    fun allowTunFalseOmitsTunInbound() {
        val root = JSONObject(ConfigBuilder.build(paths, TunnelOptions(useAdguard = false, exitEnabled = false), "Pixel 9a", allowTun = false))
        val inbounds = root.getJSONArray("inbounds")
        assertEquals(1, inbounds.length())
        assertEquals("mixed", inbounds.getJSONObject(0).getString("type"))
        val rules = root.getJSONObject("route").getJSONArray("rules")
        val sniffInbounds = (0 until rules.length())
            .map { rules.getJSONObject(it) }
            .single { it.optString("action") == "sniff" }
            .getJSONArray("inbound")
        assertEquals(1, sniffInbounds.length())
        assertEquals(ConfigBuilder.TAG_IN, sniffInbounds.getString(0))
    }

    @Test
    fun ownVpnWithExitCarriesEverythingButAdguardVpn() {
        val tun = build(TunnelOptions(useAdguard = false)).getJSONArray("inbounds").getJSONObject(1)
        assertFalse(tun.has("route_address"))
        assertEquals("com.adguard.vpn", tun.getJSONArray("exclude_package").getString(0))
    }

    @Test
    fun effectiveLeavesOutMissingApps() {
        val o = TunnelOptions().effective(adguardInstalled = false, adguardVpnInstalled = true)
        assertTrue(o.ownVpn)
        assertTrue(o.exitEnabled)
        assertFalse(TunnelOptions(exitEnabled = true).effective(true, false).exitEnabled)
    }

    @Test
    fun defaultHostnameWithoutModel() {
        assertEquals("pinohub", ConfigBuilder.defaultHostname(null))
        assertEquals("pinohub-sm-s921b", ConfigBuilder.defaultHostname("SM-S921B"))
    }

    @Test
    fun maskHidesSecrets() {
        val masked = ConfigBuilder.mask(ConfigBuilder.build(paths, TunnelOptions(authKey = "tskey-secret", exitUser = "me", exitPassword = "pw"), null))
        assertFalse(masked.contains("tskey-secret"))
        assertFalse(masked.contains("\"pw\""))
        assertTrue(masked.contains("\"auth_key\": \"***\""))
    }
}
