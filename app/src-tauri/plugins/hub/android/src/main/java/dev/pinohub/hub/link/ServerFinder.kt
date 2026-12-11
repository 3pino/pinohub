package dev.pinohub.hub.link

import dev.pinohub.hub.AppLog
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.URI
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Finds 3Pino Works Servers on the tailnet: asks `/api/health` of each online device, through
 * pinohub's own proxy. Runs only when the user asks.
 *
 * The server's port is a setting of the server, so several are tried per device: the one the user
 * typed, the one of the saved address, 8100 (the default), and the device's own name over https
 * (Tailscale Serve, port 443). A device that answers stops the search on that device. Friends who
 * joined through node sharing can often reach only one port, so a closed port costs a timeout.
 */
object ServerFinder {
    private const val TAG = "ServerFinder"
    const val DEFAULT_PORT = 8100
    private const val TIMEOUT_MS = 3_000L
    private const val PARALLEL = 8

    enum class Kind {
        /** A server with pinohub's part. */
        READY,

        /** A 3Pino Works Server older than v0.2.0 (no pinohub's part). */
        OLD,

        /** It has pinohub's part, but reports a problem (a database is down). */
        DOWN,
    }

    /** An online device of the tailnet: [dns] is its name there (empty if unknown). */
    data class Device(val name: String, val ip: String, val dns: String = "")

    data class Found(val name: String, val url: String, val kind: Kind, val version: String = "")

    data class Health(val kind: Kind, val version: String)

    /** What `/api/health` told: not a 3Pino Works Server at all (null), or what kind of one. */
    fun classify(body: String): Health? {
        val json = runCatching { JSONObject(body) }.getOrNull() ?: return null
        val apps = json.optJSONObject("apps") ?: return null
        // Every 3Pino Works Server lists its apps; anything else that answers JSON is not one
        if (!apps.has("disnans") && !apps.has("offsave") && !apps.has("pinohub")) return null
        val version = json.optString("version")
        if (!apps.has("pinohub")) return Health(Kind.OLD, version)
        return Health(if (apps.optBoolean("pinohub") && json.optBoolean("ok")) Kind.READY else Kind.DOWN, version)
    }

    /** `http://ip:port` (an IPv6 address needs brackets). */
    fun address(ip: String, port: Int): String {
        val host = if (ip.contains(':') && !ip.startsWith("[")) "[$ip]" else ip
        return "http://$host:$port"
    }

    /** The ports to try, in order: the typed one, the saved address's, the default. */
    fun ports(typed: Int?, saved: String): List<Int> {
        val savedPort = runCatching { URI(saved).port }.getOrDefault(-1).takeIf { it in 1..65535 }
        return listOfNotNull(typed?.takeIf { it in 1..65535 }, savedPort, DEFAULT_PORT).distinct()
    }

    /** The addresses to ask on one device, in order. */
    fun candidates(device: Device, ports: List<Int>): List<String> {
        val out = ports.map { address(device.ip, it) }.toMutableList()
        if (device.dns.isNotEmpty()) out.add("https://${device.dns}")
        return out
    }

    /** Ready ones first, then the others; by name. */
    fun sort(found: List<Found>): List<Found> =
        found.sortedWith(compareBy<Found> { it.kind.ordinal }.thenBy { it.name.lowercase() })

    /** Asks every device (at most [PARALLEL] at once); the ones that answer are returned. */
    fun find(devices: List<Device>, proxyPort: Int, typedPort: Int?, saved: String): List<Found> {
        val withIp = devices.filter { it.ip.isNotEmpty() }
        if (withIp.isEmpty()) return emptyList()
        val client = OkHttpClient.Builder()
            .proxy(Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", proxyPort)))
            .callTimeout(TIMEOUT_MS, TimeUnit.MILLISECONDS)
            .build()
        val ports = ports(typedPort, saved)
        val pool = Executors.newFixedThreadPool(minOf(PARALLEL, withIp.size))
        try {
            val jobs = withIp.map { d -> pool.submit(Callable<Found?> { ask(client, d, ports) }) }
            return sort(jobs.mapNotNull { runCatching { it.get() }.getOrNull() })
        } finally {
            pool.shutdownNow()
        }
    }

    private fun ask(client: OkHttpClient, device: Device, ports: List<Int>): Found? {
        for (url in candidates(device, ports)) {
            try {
                val request = Request.Builder().url("$url/api/health").build()
                client.newCall(request).execute().use { res ->
                    // A 503 still carries the body (a database is down); that is still a server
                    val health = classify(res.body?.string().orEmpty())
                    if (health != null) return Found(device.name, url, health.kind, health.version)
                }
            } catch (e: Exception) {
                // Closed, off, or not a server: the usual case for most devices
                AppLog.i(TAG, "${device.name} $url: ${e.javaClass.simpleName}")
            }
        }
        return null
    }
}
