package dev.pinohub.hub.tunnel

import android.net.Network
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.Socket
import java.net.URL
import java.text.SimpleDateFormat
import java.util.Locale
import java.util.concurrent.Callable
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

/**
 * Small connection tests for the report: DNS, TCP to an IP address (no DNS), UDP DNS and HTTPS, on
 * each path the device has (Pinohub's own default network, and every network by itself), and a
 * request through the Pinohub proxy. Pinohub is outside its own VPN and AdGuard's, so its own
 * default network is not the way other apps take; theirs goes through the proxy when AdGuard sends
 * them there. Comparing the paths shows where a "no connection at all" breaks: the underlying
 * network, the VPN, DNS, or only HTTPS. Every test is bounded in time and never throws.
 */
object NetProbe {
    // The test is a button of its own, so a test may take its time; but every test must end.
    // HTTPS can use the connect time and then the read time, so the whole run waits a little longer than that.
    private const val TIMEOUT_MS = 5_000
    private const val ABORT_SECONDS = 12L
    const val HOST = "connectivitycheck.gstatic.com"
    private val TCP_TARGETS = listOf("1.1.1.1" to 443, "8.8.8.8" to 443)
    private const val TCP6_TARGET = "2606:4700:4700::1111"
    private const val DNS_SERVER = "1.1.1.1"
    private const val SLOW_MS = 2_000L
    /** What is asked for through the proxy: the external IP check's address ([Diagnostics.testInternet]). */
    const val PROXY_HOST = "api.ipify.org"

    enum class Kind { DNS, TCP, TCP6, UDP, HTTPS }

    data class Outcome(val ok: Boolean, val ms: Long, val detail: String) {
        override fun toString(): String =
            if (ok) "ok ${ms}ms" + (if (detail.isEmpty()) "" else ": $detail") else "FAIL ${ms}ms: $detail"
    }

    data class Probe(val name: String, val kind: Kind, val outcome: Outcome)

    /** A path to test: [network] null is Pinohub's own default network. [vpn]: the path is a VPN network. */
    data class PathSpec(val label: String, val network: Network?, val vpn: Boolean)

    data class PathResult(val label: String, val vpn: Boolean, val probes: List<Probe>)

    /** Runs [block], timing it; a failure is the outcome, not an exception. */
    fun timed(block: () -> String): Outcome {
        val start = System.nanoTime()
        val elapsed = { (System.nanoTime() - start) / 1_000_000 }
        return try {
            val detail = block()
            Outcome(true, elapsed(), detail)
        } catch (t: Throwable) {
            Outcome(false, elapsed(), "${t.javaClass.simpleName}: ${t.message.orEmpty().take(80)}")
        }
    }

    // ---- the pure parts (tested) ----

    /** A DNS query for the A records of [name]: the packet to send to a resolver. */
    fun dnsQuery(name: String, id: Int): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        out.write(id shr 8)
        out.write(id and 0xff)
        out.write(0x01) // recursion desired
        out.write(0x00)
        out.write(0x00)
        out.write(0x01) // one question
        repeat(6) { out.write(0) } // no answers, authorities, additionals
        for (label in name.split('.')) {
            out.write(label.length)
            out.write(label.toByteArray(Charsets.US_ASCII))
        }
        out.write(0)
        out.write(0x00)
        out.write(0x01) // A
        out.write(0x00)
        out.write(0x01) // IN
        return out.toByteArray()
    }

    /** What a DNS answer says; throws when it is not the answer to the query [id]. */
    fun dnsSummary(buf: ByteArray, length: Int, id: Int): String {
        if (length < 12) throw IOException("short answer ($length bytes)")
        val got = ((buf[0].toInt() and 0xff) shl 8) or (buf[1].toInt() and 0xff)
        if (got != id) throw IOException("answer to another query")
        val rcode = buf[3].toInt() and 0x0f
        val answers = ((buf[6].toInt() and 0xff) shl 8) or (buf[7].toInt() and 0xff)
        if (rcode != 0) throw IOException("rcode $rcode")
        return "$answers answers"
    }

    /** Device clock minus the server's `Date` header, in milliseconds; null when there is none or it is unreadable. */
    fun clockSkewMs(dateHeader: String?, nowMs: Long): Long? {
        if (dateHeader.isNullOrBlank()) return null
        val parsed = runCatching {
            SimpleDateFormat("EEE, dd MMM yyyy HH:mm:ss zzz", Locale.US).parse(dateHeader)
        }.getOrNull() ?: return null
        return nowMs - parsed.time
    }

    private fun skewText(ms: Long): String = "clock ${if (ms >= 0) "+" else "-"}${Math.abs(ms) / 1000}s vs server"

    /** What the results say, in plain sentences, to read first. */
    fun summarize(paths: List<PathResult>): List<String> {
        fun PathResult.ok(kind: Kind) = probes.filter { it.kind == kind }.let { list -> list.isNotEmpty() && list.any { it.outcome.ok } }
        fun PathResult.failed(kind: Kind) = probes.filter { it.kind == kind }.let { list -> list.isNotEmpty() && list.none { it.outcome.ok } }
        val out = mutableListOf<String>()
        val plain = paths.filter { !it.vpn }
        val vpns = paths.filter { it.vpn }
        if (paths.isEmpty()) return listOf("no network to test")
        if (plain.none { it.ok(Kind.TCP) }) {
            out += "NO underlying network reaches the internet (TCP to an IP address fails on every non-VPN network)"
        }
        for (p in vpns) {
            when {
                p.failed(Kind.TCP) && plain.any { it.ok(Kind.TCP) } ->
                    out += "${p.label}: TCP fails while a non-VPN network works: the VPN path is broken"
                p.ok(Kind.TCP) && p.failed(Kind.DNS) ->
                    out += "${p.label}: TCP works, DNS fails: the VPN's DNS is broken"
                p.ok(Kind.TCP) && p.ok(Kind.DNS) && p.failed(Kind.HTTPS) ->
                    out += "${p.label}: TCP and DNS work, HTTPS fails (TLS, packet size, clock or interception)"
                p.ok(Kind.TCP) && p.failed(Kind.UDP) ->
                    out += "${p.label}: TCP works, UDP fails: the VPN does not pass UDP"
            }
        }
        val default = paths.firstOrNull()
        if (default != null && !default.vpn) {
            when {
                default.ok(Kind.TCP) && default.failed(Kind.DNS) -> out += "${default.label}: TCP works, DNS fails"
                default.ok(Kind.TCP) && default.ok(Kind.DNS) && default.failed(Kind.HTTPS) ->
                    out += "${default.label}: TCP and DNS work, HTTPS fails"
            }
        }
        for (p in paths) {
            if (p.ok(Kind.TCP) && p.failed(Kind.TCP6)) {
                out += "${p.label}: IPv4 connects, IPv6 does not (a site with IPv6 can wait for it before it falls back to IPv4)"
            }
            val https = p.probes.firstOrNull { it.kind == Kind.HTTPS }?.outcome
            val tcpMs = p.probes.filter { it.kind == Kind.TCP && it.outcome.ok }.minOfOrNull { it.outcome.ms }
            if (https != null && https.ok && https.ms >= SLOW_MS && tcpMs != null && tcpMs < SLOW_MS / 2) {
                out += "${p.label}: HTTPS took ${https.ms}ms while TCP took ${tcpMs}ms: something slows the TLS handshake or the name lookup"
            }
        }
        if (out.isEmpty()) out += "every test passed on every path"
        return out
    }

    /** What the screen's row names (`connectionSummary` in checks.ts): what was checked, and what of it failed. */
    data class Summary(val checked: List<String>, val failed: List<String>) {
        val ok get() = checked.isNotEmpty() && failed.isEmpty()
    }

    /**
     * What the screen says about a run (the report has every detail).
     *
     * The first of [paths] is Pinohub's own default network, named 直接接続 (VPN 経由 when it is a VPN), with each of
     * its tests that failed on all of its targets. IPv6 and the other networks are not named: a network without IPv6
     * is not a fault. [adguardVpn]: whether AdGuard VPN's SOCKS5 takes this device; null when it is not used.
     * [proxy]: the request through the Pinohub proxy ([throughProxy]); null while the core is stopped.
     */
    fun summary(paths: List<PathResult>, adguardVpn: Boolean?, proxy: Outcome?): Summary {
        val checked = mutableListOf<String>()
        val failed = mutableListOf<String>()
        paths.firstOrNull()?.let { own ->
            val name = if (own.vpn) "VPN 経由" else "直接接続"
            checked += name
            val tests = listOf(Kind.DNS, Kind.TCP, Kind.UDP, Kind.HTTPS).filter { kind ->
                own.probes.filter { it.kind == kind }.let { list -> list.isNotEmpty() && list.none { it.outcome.ok } }
            }
            if (tests.isNotEmpty()) failed += "${name}の ${tests.joinToString("・")}"
        }
        adguardVpn?.let {
            checked += "AdGuard VPN"
            if (!it) failed += "AdGuard VPN"
        }
        proxy?.let {
            checked += "Pinohub 経由"
            if (!it.ok) failed += "Pinohub 経由"
        }
        return Summary(checked, failed)
    }

    fun render(paths: List<PathResult>): String {
        val sb = StringBuilder()
        for (line in summarize(paths)) sb.append("=> ").append(line).append('\n')
        for (p in paths) {
            sb.append(p.label).append(if (p.vpn) "  [VPN]" else "").append('\n')
            for (probe in p.probes) sb.append("  ${probe.name}: ${probe.outcome}\n")
        }
        return sb.toString().trimEnd()
    }

    // ---- the tests that touch the network ----

    private fun dns(net: Network?, host: String): Outcome = timed {
        val all = if (net != null) net.getAllByName(host) else InetAddress.getAllByName(host)
        all.joinToString(" ") { it.hostAddress.orEmpty() }.take(80)
    }

    private fun tcp(net: Network?, ip: String, port: Int): Outcome = timed {
        val socket = net?.socketFactory?.createSocket() ?: Socket()
        socket.use {
            it.connect(InetSocketAddress(InetAddress.getByName(ip), port), TIMEOUT_MS)
            "connected"
        }
    }

    private fun udpDns(net: Network?, server: String): Outcome = timed {
        val id = 0x2a2a
        val query = dnsQuery("example.com", id)
        DatagramSocket().use { socket ->
            net?.bindSocket(socket)
            socket.soTimeout = TIMEOUT_MS
            socket.send(DatagramPacket(query, query.size, InetAddress.getByName(server), 53))
            val buf = ByteArray(512)
            val packet = DatagramPacket(buf, buf.size)
            socket.receive(packet)
            dnsSummary(buf, packet.length, id)
        }
    }

    /** `generate_204`: 204 is the answer when the connection is free; anything else is a login page or a block. */
    private fun https(net: Network?, url: String): Outcome = timed {
        val target = URL(url)
        val conn = (if (net != null) net.openConnection(target) else target.openConnection()) as HttpURLConnection
        conn.connectTimeout = TIMEOUT_MS
        conn.readTimeout = TIMEOUT_MS
        conn.instanceFollowRedirects = false
        try {
            val code = conn.responseCode
            val skew = clockSkewMs(conn.getHeaderField("Date"), System.currentTimeMillis())?.let { skewText(it) }
            if (code != 204) throw IOException("HTTP $code, expected 204" + (skew?.let { " ($it)" } ?: ""))
            "HTTP 204" + (skew?.let { ", $it" } ?: "")
        } finally {
            conn.disconnect()
        }
    }

    /**
     * A request through the Pinohub proxy on this device, on to AdGuard VPN when that is used. The host goes to the
     * proxy as a name, so the core's log shows it, and the home screen's check does not count it as another app's
     * traffic ([Checks.countInbound]).
     */
    fun throughProxy(port: Int, url: String = "https://$PROXY_HOST"): Outcome = timed {
        val client = OkHttpClient.Builder()
            .proxy(Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", port)))
            .callTimeout(ABORT_SECONDS, TimeUnit.SECONDS)
            .build()
        try {
            client.newCall(Request.Builder().url(url).build()).execute().use { response ->
                if (!response.isSuccessful) throw IOException("HTTP ${response.code}")
                "HTTP ${response.code}"
            }
        } finally {
            client.connectionPool.evictAll()
        }
    }

    /** Runs the tests on every path at once; twelve seconds at most. */
    fun run(specs: List<PathSpec>): List<PathResult> {
        if (specs.isEmpty()) return emptyList()
        val pool = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-netprobe").apply { isDaemon = true } }
        try {
            class Job(val spec: PathSpec, val name: String, val kind: Kind, val task: () -> Outcome)
            val jobs = specs.flatMap { spec ->
                val n = spec.network
                buildList {
                    add(Job(spec, "DNS $HOST", Kind.DNS) { dns(n, HOST) })
                    TCP_TARGETS.forEach { (ip, port) -> add(Job(spec, "TCP $ip:$port", Kind.TCP) { tcp(n, ip, port) }) }
                    add(Job(spec, "TCP [$TCP6_TARGET]:443", Kind.TCP6) { tcp(n, TCP6_TARGET, 443) })
                    add(Job(spec, "UDP DNS $DNS_SERVER:53", Kind.UDP) { udpDns(n, DNS_SERVER) })
                    add(Job(spec, "HTTPS $HOST", Kind.HTTPS) { https(n, "https://$HOST/generate_204") })
                }
            }
            val futures = jobs.map { job -> pool.submit(Callable { job.task() }) }
            val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(ABORT_SECONDS)
            val results = jobs.indices.map { i ->
                val left = (deadline - System.nanoTime()).coerceAtLeast(0)
                try {
                    futures[i].get(left, TimeUnit.NANOSECONDS)
                } catch (e: TimeoutException) {
                    futures[i].cancel(true)
                    Outcome(false, ABORT_SECONDS * 1000, "no answer in ${ABORT_SECONDS}s")
                } catch (e: ExecutionException) {
                    Outcome(false, 0, e.cause?.javaClass?.simpleName ?: "failed")
                }
            }
            return specs.map { spec ->
                val probes = jobs.indices.filter { jobs[it].spec === spec }.map { Probe(jobs[it].name, jobs[it].kind, results[it]) }
                PathResult(spec.label, spec.vpn, probes)
            }
        } finally {
            pool.shutdownNow()
        }
    }
}
