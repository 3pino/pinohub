package dev.pinohub.hub.tunnel

import dev.pinohub.hub.tunnel.NetProbe.Kind
import dev.pinohub.hub.tunnel.NetProbe.Outcome
import dev.pinohub.hub.tunnel.NetProbe.PathResult
import dev.pinohub.hub.tunnel.NetProbe.Probe
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class NetProbeTest {
    private val ok = Outcome(true, 12, "")
    private val bad = Outcome(false, 3000, "SocketTimeoutException: timed out")

    /** A path where each kind of test has the given result. */
    private fun path(label: String, vpn: Boolean, dns: Outcome, tcp: Outcome, udp: Outcome, https: Outcome, tcp6: Outcome = tcp) = PathResult(
        label,
        vpn,
        listOf(
            Probe("DNS", Kind.DNS, dns),
            Probe("TCP a", Kind.TCP, tcp),
            Probe("TCP b", Kind.TCP, tcp),
            Probe("TCP6", Kind.TCP6, tcp6),
            Probe("UDP", Kind.UDP, udp),
            Probe("HTTPS", Kind.HTTPS, https),
        ),
    )

    private val good = { label: String, vpn: Boolean -> path(label, vpn, ok, ok, ok, ok) }

    @Test
    fun dnsQueryHasTheQuestion() {
        val q = NetProbe.dnsQuery("example.com", 0x1234)
        assertEquals(0x12, q[0].toInt())
        assertEquals(0x34, q[1].toInt())
        // 12-byte header, then 7 "example" 3 "com" 0, type A, class IN
        assertEquals(12 + 1 + 7 + 1 + 3 + 1 + 4, q.size)
        assertEquals(7, q[12].toInt())
        assertEquals('e'.code, q[13].toInt())
        assertEquals(1, q[5].toInt()) // one question
    }

    @Test
    fun readsADnsAnswer() {
        val answer = ByteArray(40)
        answer[0] = 0x2a
        answer[1] = 0x2a
        answer[2] = 0x81.toByte()
        answer[3] = 0x80.toByte() // no error
        answer[7] = 2
        assertEquals("2 answers", NetProbe.dnsSummary(answer, answer.size, 0x2a2a))
    }

    @Test
    fun anErrorOrAnotherAnswerIsAFailure() {
        val answer = ByteArray(40)
        answer[0] = 0x2a
        answer[1] = 0x2a
        answer[3] = 0x83.toByte() // NXDOMAIN
        try {
            NetProbe.dnsSummary(answer, answer.size, 0x2a2a)
            fail("rcode 3 must fail")
        } catch (e: java.io.IOException) {
            assertTrue(e.message!!.contains("rcode 3"))
        }
        try {
            NetProbe.dnsSummary(answer, answer.size, 0x1111)
            fail("another id must fail")
        } catch (e: java.io.IOException) {
            assertTrue(e.message!!.contains("another"))
        }
        try {
            NetProbe.dnsSummary(answer, 5, 0x2a2a)
            fail("a short answer must fail")
        } catch (e: java.io.IOException) {
            assertTrue(e.message!!.contains("short"))
        }
    }

    @Test
    fun clockSkew() {
        val now = 1_798_000_000_000L // 2026-12-23 04:26:40 UTC
        val header = "Wed, 23 Dec 2026 04:26:30 GMT"
        assertEquals(10_000L, NetProbe.clockSkewMs(header, now))
        assertEquals(-5_000L, NetProbe.clockSkewMs("Wed, 23 Dec 2026 04:26:45 GMT", now))
        assertNull(NetProbe.clockSkewMs(null, now))
        assertNull(NetProbe.clockSkewMs("", now))
        assertNull(NetProbe.clockSkewMs("yesterday", now))
    }

    @Test
    fun timedTurnsAFailureIntoAnOutcome() {
        val failed = NetProbe.timed { throw java.net.SocketTimeoutException("connect timed out") }
        assertEquals(false, failed.ok)
        assertEquals("SocketTimeoutException: connect timed out", failed.detail)
        val passed = NetProbe.timed { "fine" }
        assertEquals(true, passed.ok)
        assertEquals("fine", passed.detail)
    }

    @Test
    fun outcomeText() {
        assertEquals("ok 12ms", ok.toString())
        assertEquals("ok 5ms: HTTP 204", Outcome(true, 5, "HTTP 204").toString())
        assertEquals("FAIL 3000ms: SocketTimeoutException: timed out", bad.toString())
    }

    @Test
    fun everythingPassing() {
        assertEquals(listOf("every test passed on every path"), NetProbe.summarize(listOf(good("default", true), good("wifi", false))))
    }

    @Test
    fun noUnderlyingNetwork() {
        val dead = path("wifi", false, bad, bad, bad, bad)
        val lines = NetProbe.summarize(listOf(dead))
        assertTrue(lines.single().startsWith("NO underlying network"))
    }

    @Test
    fun theVpnPathIsBrokenWhileTheNetworkWorks() {
        // The case "everything looks fine, but nothing connects": the default path is the VPN and all of it fails
        val vpn = path("default", true, bad, bad, bad, bad)
        val lines = NetProbe.summarize(listOf(vpn, good("wifi", false)))
        assertEquals(1, lines.size)
        assertTrue(lines[0].contains("the VPN path is broken"))
    }

    @Test
    fun theVpnsDnsIsBroken() {
        val vpn = path("default", true, bad, ok, ok, bad)
        val lines = NetProbe.summarize(listOf(vpn, good("wifi", false)))
        assertEquals(1, lines.size)
        assertTrue(lines[0].contains("DNS is broken"))
    }

    @Test
    fun httpsFailsAloneOnTheVpn() {
        val vpn = path("default", true, ok, ok, ok, bad)
        val lines = NetProbe.summarize(listOf(vpn, good("wifi", false)))
        assertTrue(lines.single().contains("HTTPS fails"))
    }

    @Test
    fun theVpnDoesNotPassUdp() {
        val vpn = path("default", true, ok, ok, bad, ok)
        val lines = NetProbe.summarize(listOf(vpn, good("wifi", false)))
        assertTrue(lines.single().contains("UDP fails"))
    }

    @Test
    fun withoutAVpnTheDefaultPathIsReadToo() {
        val lines = NetProbe.summarize(listOf(path("default", false, bad, ok, ok, bad)))
        assertTrue(lines.single().contains("DNS fails"))
    }

    @Test
    fun rendersTheSummaryFirst() {
        val text = NetProbe.render(listOf(path("default", true, bad, bad, bad, bad), good("wifi", false)))
        val lines = text.lines()
        assertTrue(lines[0].startsWith("=> "))
        assertTrue(text.contains("default  [VPN]"))
        assertTrue(text.contains("  TCP a: FAIL 3000ms: SocketTimeoutException: timed out"))
    }

    @Test
    fun ipv6FailsWhileIpv4Works() {
        val lines = NetProbe.summarize(listOf(path("default", false, ok, ok, ok, ok, tcp6 = bad)))
        assertTrue(lines.single().contains("IPv4 connects, IPv6 does not"))
    }

    @Test
    fun aSlowHttpsIsToldWhenTcpIsFast() {
        val slow = Outcome(true, 3127, "HTTP 204")
        val lines = NetProbe.summarize(listOf(path("default", false, ok, ok, ok, slow)))
        assertTrue(lines.single().contains("HTTPS took 3127ms while TCP took 12ms"))
    }

    @Test
    fun theScreenNamesWhatFailedOnWhatAppsUse() {
        assertEquals(emptyList<String>(), NetProbe.failures(listOf(good("default", false)), ok))
        assertEquals(emptyList<String>(), NetProbe.failures(listOf(good("default", false)), null))
        assertEquals(listOf("DNS", "HTTPS"), NetProbe.failures(listOf(path("default", false, bad, ok, ok, bad)), null))
        assertEquals(listOf("Pinohub 経由", "UDP"), NetProbe.failures(listOf(path("default", true, ok, ok, bad, ok)), bad))
        // One target of two answering is enough; IPv6 and another network's failures are the report's
        val one = PathResult("default", false, listOf(Probe("TCP a", Kind.TCP, bad), Probe("TCP b", Kind.TCP, ok)))
        assertEquals(emptyList<String>(), NetProbe.failures(listOf(one), null))
        val noIpv6 = path("default", false, ok, ok, ok, ok, tcp6 = bad)
        assertEquals(emptyList<String>(), NetProbe.failures(listOf(noIpv6, path("mobile", false, bad, bad, bad, bad)), ok))
    }

    @Test
    fun noNetworkAtAll() {
        assertEquals(listOf("no network to test"), NetProbe.summarize(emptyList()))
    }
}
