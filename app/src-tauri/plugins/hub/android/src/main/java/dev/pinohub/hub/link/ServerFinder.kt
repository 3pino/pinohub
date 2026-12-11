package dev.pinohub.hub.link

import dev.pinohub.hub.AppLog
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.net.InetSocketAddress
import java.net.Proxy
import java.util.concurrent.Callable
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Finds 3Pino Works Servers on the tailnet: asks `/api/health` on port 8100 of each online device,
 * through pinohub's own proxy. Runs only when the user asks. Friends who joined through node sharing
 * can reach port 8100 only, so that is the only port asked.
 */
object ServerFinder {
    private const val TAG = "ServerFinder"
    const val PORT = 8100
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

    data class Found(val name: String, val url: String, val kind: Kind)

    /** What `/api/health` told: not a 3Pino Works Server at all (null), a ready one, or an old one. */
    fun classify(body: String): Kind? {
        val json = runCatching { JSONObject(body) }.getOrNull() ?: return null
        val apps = json.optJSONObject("apps") ?: return null
        // The old health had `ok` only; every 3Pino Works Server lists its apps
        if (!apps.has("disnans") && !apps.has("offsave") && !apps.has("pinohub")) return null
        if (!apps.has("pinohub")) return Kind.OLD
        return if (apps.optBoolean("pinohub") && json.optBoolean("ok")) Kind.READY else Kind.DOWN
    }

    /** `http://ip:8100` (an IPv6 address needs brackets). */
    fun address(ip: String): String {
        val host = if (ip.contains(':') && !ip.startsWith("[")) "[$ip]" else ip
        return "http://$host:$PORT"
    }

    /** Ready ones first, then the others; by name. */
    fun sort(found: List<Found>): List<Found> =
        found.sortedWith(compareBy<Found> { it.kind.ordinal }.thenBy { it.name.lowercase() })

    /** Asks every device `(name, ip)` at once (at most [PARALLEL]); the ones that answer are returned. */
    fun find(devices: List<Pair<String, String>>, proxyPort: Int): List<Found> {
        if (devices.isEmpty()) return emptyList()
        val client = OkHttpClient.Builder()
            .proxy(Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", proxyPort)))
            .callTimeout(TIMEOUT_MS, TimeUnit.MILLISECONDS)
            .build()
        val pool = Executors.newFixedThreadPool(minOf(PARALLEL, devices.size))
        try {
            val jobs = devices.map { (name, ip) ->
                pool.submit(Callable<Found?> { ask(client, name, ip) })
            }
            return sort(jobs.mapNotNull { runCatching { it.get() }.getOrNull() })
        } finally {
            pool.shutdownNow()
        }
    }

    private fun ask(client: OkHttpClient, name: String, ip: String): Found? {
        if (ip.isEmpty()) return null
        val url = address(ip)
        return try {
            val request = Request.Builder().url("$url/api/health").build()
            client.newCall(request).execute().use { res ->
                // 503 still carries the body (a database is down); that is still a server
                val kind = classify(res.body?.string().orEmpty()) ?: return null
                Found(name, url, kind)
            }
        } catch (e: Exception) {
            // Not a server, or off: the usual case for most devices
            AppLog.i(TAG, "$name: ${e.javaClass.simpleName}")
            null
        }
    }
}
