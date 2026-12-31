package dev.pinohub.hub.push

import org.json.JSONObject
import java.net.URI
import java.security.SecureRandom

/**
 * The messages between pinohub and 3pino Works Server (pino-works-server, crates/pinohub):
 *
 *   pinohub -> {"type":"hello","device":"<id>","name":"Pixel 9a","platform":"android"}
 *   server  -> {"type":"ready","login":"alice@github","name":"alice","up":true}
 *   server  -> {"type":"msg","seq":12,"app":"disnans","data":{...},"at":1765400000000}
 *   pinohub -> {"type":"ack","seq":12}
 *   pinohub -> {"type":"up","app":"offsave","data":{...}}   (only when ready said "up":true)
 */
object PushProtocol {
    const val WS_PATH = "/pinohub/api/ws"

    sealed class Incoming {
        /** [up]: the server takes `up` messages (servers before v0.3.3 do not). */
        data class Ready(val login: String, val name: String, val up: Boolean = false) : Incoming()
        data class Msg(val seq: Long, val app: String, val data: JSONObject, val at: Long) : Incoming()
        data class Error(val message: String) : Incoming()
        object Unknown : Incoming()
    }

    /**
     * The server's address as typed (`host:8100`, `http://host:8100/`, `https://host.ts.net`)
     * -> `http://host:8100` / `https://host.ts.net`. Empty stays empty; null: not an address.
     */
    fun normalizeServer(input: String): String? {
        var s = input.trim()
        if (s.isEmpty()) return ""
        if (!s.contains("://")) s = "http://$s"
        val uri = runCatching { URI(s) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme != "http" && scheme != "https") return null
        val host = uri.host?.takeIf { it.isNotEmpty() } ?: return null
        if (uri.rawQuery != null || uri.rawFragment != null) return null
        val path = (uri.rawPath ?: "").trimEnd('/').removeSuffix("/pinohub")
        if (path.isNotEmpty()) return null
        val port = if (uri.port > 0) ":${uri.port}" else ""
        val h = if (host.contains(':') && !host.startsWith("[")) "[$host]" else host
        return "$scheme://$h$port"
    }

    fun wsUrl(server: String): String =
        server.replaceFirst(Regex("^http"), "ws") + WS_PATH

    fun apiUrl(server: String, path: String): String = "$server/pinohub/api/$path"

    /** [os]: the OS's name and version. [apps]: the installed apps of 3pino Works and their versions. */
    fun hello(device: String, name: String, os: String, apps: Map<String, String>): String =
        JSONObject().put("type", "hello").put("device", device).put("name", name).put("platform", "android")
            .put("os", os).put("apps", JSONObject(apps)).toString()

    fun ack(seq: Long): String = JSONObject().put("type", "ack").put("seq", seq).toString()

    /** An app's message to its part of the server, sent on the app's behalf. */
    fun up(app: String, data: JSONObject): String =
        JSONObject().put("type", "up").put("app", app).put("data", data).toString()

    fun parse(text: String): Incoming {
        val o = runCatching { JSONObject(text) }.getOrNull() ?: return Incoming.Unknown
        return when (o.optString("type")) {
            "ready" -> Incoming.Ready(o.optString("login"), o.optString("name"), o.optBoolean("up"))
            "msg" -> {
                val seq = o.optLong("seq", -1)
                val app = o.optString("app")
                if (seq < 0 || app.isEmpty()) return Incoming.Unknown
                Incoming.Msg(seq, app, o.optJSONObject("data") ?: JSONObject(), o.optLong("at"))
            }
            "error" -> Incoming.Error(o.optString("message"))
            else -> Incoming.Unknown
        }
    }

    private const val ID_CHARS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"

    /** 32 characters of `A-Za-z0-9_-` (192 bits). */
    fun newDeviceId(): String {
        val r = SecureRandom()
        return String(CharArray(32) { ID_CHARS[r.nextInt(ID_CHARS.length)] })
    }
}
