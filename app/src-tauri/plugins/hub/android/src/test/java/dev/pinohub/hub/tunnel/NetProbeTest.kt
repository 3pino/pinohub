package dev.pinohub.hub.tunnel

import dev.pinohub.hub.tunnel.NetProbe.Kind
import dev.pinohub.hub.tunnel.NetProbe.Outcome
import dev.pinohub.hub.tunnel.NetProbe.PathResult
import dev.pinohub.hub.tunnel.NetProbe.Probe
import dev.pinohub.hub.tunnel.NetProbe.Summary
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.DataInputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.atomic.AtomicReference
import kotlin.concurrent.thread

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

    /**
     * A SOCKS5 proxy on this machine: keeps the name it was asked for in [asked] and answers the request with [reply]
     * (0: connected). When connected, it answers the HTTP request that follows with 200.
     */
    private fun fakeProxy(reply: Int, asked: AtomicReference<String>): ServerSocket {
        val server = ServerSocket(0, 10, InetAddress.getByName("127.0.0.1"))
        thread(isDaemon = true) {
            while (!server.isClosed) {
                runCatching {
                    server.accept().use { socket ->
                        val input = DataInputStream(socket.getInputStream())
                        val output = socket.getOutputStream()
                        // The greeting: the version and the methods offered. None is needed here
                        input.readByte()
                        input.readFully(ByteArray(input.readUnsignedByte()))
                        output.write(byteArrayOf(5, 0))
                        // The request: version, CONNECT, reserved, the address's type (3: a name), the address, the port
                        val type = ByteArray(4).also { input.readFully(it) }[3].toInt()
                        val address = ByteArray(if (type == 3) input.readUnsignedByte() else if (type == 4) 16 else 4)
                        input.readFully(address)
                        if (type == 3) asked.set(String(address))
                        input.readUnsignedShort()
                        output.write(byteArrayOf(5, reply.toByte(), 0, 1, 127, 0, 0, 1, 0, 80))
                        if (reply == 0) {
                            val request = input.bufferedReader()
                            while (!request.readLine().isNullOrEmpty()) Unit
                            output.write("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
                        }
                    }
                }
            }
        }
        return server
    }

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
    fun theScreenSaysWhatWasCheckedAndWhatFailed() {
        // The core stopped and no AdGuard VPN: only Pinohub's own network was looked at, and the row says so
        assertEquals(Summary(listOf("直接接続"), emptyList()), NetProbe.summary(listOf(good("default", false)), null, null))
        assertEquals(
            Summary(listOf("直接接続", "AdGuard VPN", "Pinohub 経由"), emptyList()),
            NetProbe.summary(listOf(good("default", false)), true, ok),
        )
        // Other apps cannot connect although Pinohub's own network is fine: AdGuard VPN, the proxy
        val blocked = NetProbe.summary(listOf(good("default", false)), false, bad)
        assertEquals(listOf("AdGuard VPN", "Pinohub 経由"), blocked.failed)
        assertEquals(false, blocked.ok)
        assertEquals(
            listOf("直接接続 の DNS・HTTPS"),
            NetProbe.summary(listOf(path("default", false, bad, ok, ok, bad)), null, null).failed,
        )
        // Pinohub's own traffic in a VPN is not a direct connection
        assertEquals(listOf("VPN 経由 の UDP"), NetProbe.summary(listOf(path("default", true, ok, ok, bad, ok)), null, null).failed)
        // One target of two answering is enough; IPv6 and another network's failures are the report's
        val one = PathResult("default", false, listOf(Probe("TCP a", Kind.TCP, bad), Probe("TCP b", Kind.TCP, ok)))
        assertTrue(NetProbe.summary(listOf(one), null, null).ok)
        val noIpv6 = path("default", false, ok, ok, ok, ok, tcp6 = bad)
        assertTrue(NetProbe.summary(listOf(noIpv6, path("mobile", false, bad, bad, bad, bad)), null, ok).ok)
    }

    @Test
    fun theProxyGetsTheNameAndTheRequestIsNotAnotherAppsTraffic() {
        val asked = AtomicReference<String>()
        val outcome = fakeProxy(0, asked).use { NetProbe.throughProxy(it.localPort, "http://${NetProbe.PROXY_HOST}/") }
        assertTrue(outcome.toString(), outcome.ok)
        assertEquals("api.ipify.org", asked.get())
        // The home screen's check must not take it for another app's traffic
        val line = "+0900 2026-12-09 22:00:00 INFO [1 0ms] inbound/mixed[in]: inbound connection to ${asked.get()}:443"
        assertEquals(0 to 0, Checks.countInbound(line, 0))
    }

    @Test
    fun aProxyThatListensButDoesNotGetThroughIsAFailure() {
        val outcome = fakeProxy(1, AtomicReference()).use { NetProbe.throughProxy(it.localPort, "http://${NetProbe.PROXY_HOST}/") }
        assertEquals(outcome.toString(), false, outcome.ok)
    }

    @Test
    fun noNetworkAtAll() {
        assertEquals(listOf("no network to test"), NetProbe.summarize(emptyList()))
    }
}
