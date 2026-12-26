package dev.pinohub.hub.tunnel

import android.content.Context
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.OutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream

/**
 * AdGuard's settings export (a zip of JSON files under `json/`, filters and userscripts). Other apps cannot
 * read AdGuard's settings, but the user can export them: pinohub reads the parts the chain needs
 * and writes a fixed copy for AdGuard to import. Seen with AdGuard 4.16 (Manifest `id` 88).
 *
 * A missing file is "unknown". A `null` value is not: a fresh AdGuard exports `null` for what
 * was never changed (HTTPS filtering, for one), and [fix] writes those too.
 */
object AdGuardBackup {
    const val FILTERING = "json/filtering_settings.json"
    const val PROXY = "json/outbound_proxy_settings.json"
    const val PROTECTION = "json/protection_settings.json"
    const val HTTPS = "json/https_filtering_settings.json"
    const val INTEGRATION = "json/integration_settings.json"
    const val AUTOMATION = "json/automation_settings.json"

    private val READ = setOf(FILTERING, PROXY, PROTECTION, HTTPS, INTEGRATION, AUTOMATION)

    /**
     * The name of the fixed copy. It holds AdGuard's Automation password: res/xml's backup rules name it, as before
     * Android 10 it is in pinohub's own folder ([dev.pinohub.hub.Downloads]), which is backed up.
     */
    const val FIXED_FILE = "adguard_settings_pinohub.zip"

    /** The tailnet (CGNAT) range AdGuard leaves out of its VPN by default. */
    private const val TAILNET_START = (100L shl 24) or (64L shl 16)
    private const val TAILNET_END = TAILNET_START + (1L shl 22) - 1

    class Analysis(val items: List<Checks.Item>, val needsFix: Boolean, val pin: String?)

    // ---- reading and writing the zip ----
    //
    // AdGuard stores some entries uncompressed with their sizes after the data (a "data
    // descriptor"). ZipInputStream cannot read past those (the JVM throws, Android just stops:
    // the rest of the zip went missing). ZipFile reads the central directory instead, so the
    // export is copied to a file first.

    fun read(ctx: Context, uri: Uri): Map<String, JSONObject> = withCopy(ctx, uri) { readZip(it) }

    /** Copies the zip at [src] to [out], with the entries in [replace] swapped for new text. */
    fun write(ctx: Context, src: Uri, out: OutputStream, replace: Map<String, String>) =
        withCopy(ctx, src) { writeZip(it, out, replace) }

    private fun <T> withCopy(ctx: Context, uri: Uri, block: (File) -> T): T {
        val file = File(ctx.cacheDir, "adguard_settings.zip")
        try {
            val input = ctx.contentResolver.openInputStream(uri) ?: error("cannot open the file")
            input.use { i -> file.outputStream().use { i.copyTo(it) } }
            return block(file)
        } finally {
            file.delete()
        }
    }

    fun readZip(file: File): Map<String, JSONObject> {
        val out = mutableMapOf<String, JSONObject>()
        ZipFile(file).use { zip ->
            for (e in zip.entries()) {
                if (e.name in READ) {
                    out[e.name] = JSONObject(zip.getInputStream(e).use { it.readBytes() }.toString(Charsets.UTF_8))
                }
            }
        }
        if (out.isEmpty()) error("AdGuard の設定ファイルではありません")
        return out
    }

    /** Every entry in the same order; stored ones stay stored, the replaced ones are compressed. */
    fun writeZip(file: File, out: OutputStream, replace: Map<String, String>) {
        ZipFile(file).use { zin ->
            ZipOutputStream(out.buffered()).use { zout ->
                for (e in zin.entries()) {
                    val text = replace[e.name]?.toByteArray(Charsets.UTF_8)
                    val entry = ZipEntry(e.name).apply { if (e.time >= 0) time = e.time }
                    if (text == null && e.method == ZipEntry.STORED) {
                        entry.method = ZipEntry.STORED
                        entry.size = e.size
                        entry.compressedSize = e.size
                        entry.crc = e.crc
                    }
                    zout.putNextEntry(entry)
                    if (text != null) zout.write(text) else zin.getInputStream(e).use { it.copyTo(zout) }
                    zout.closeEntry()
                }
            }
        }
    }

    // ---- what is set ----

    private fun JSONObject.value(key: String): Any? = if (has(key) && !isNull(key)) get(key) else null

    fun analyze(json: Map<String, JSONObject>, pkg: String, port: Int): Analysis {
        val items = mutableListOf<Checks.Item>()
        var needsFix = false
        fun ok(what: String) {
            items += Checks.Item(Checks.Level.OK, what)
        }
        fun bad(what: String, fix: String = "") {
            items += Checks.Item(Checks.Level.BAD, what, fix)
            needsFix = true
        }
        fun unknown(what: String) {
            items += Checks.Item(Checks.Level.WARN, what, "ファイルに含まれていません")
        }

        // pinohub must not be routed through AdGuard (its own traffic would loop back into it).
        val routed = json[FILTERING]?.optJSONObject("TrafficFilteringPermissionsList")
        when {
            routed == null -> unknown("Pinohub を AdGuard の対象外にする")
            routed.value(pkg) == false -> ok("Pinohub は AdGuard の対象外です")
            else -> bad("Pinohub が AdGuard の対象です")
        }

        val proxy = json[PROXY]
        when {
            proxy == null -> unknown("プロキシサーバー")
            proxyIsPinohub(proxy, port) -> ok("プロキシサーバーは Pinohub（127.0.0.1:$port）です")
            else -> bad("プロキシサーバーが Pinohub ではありません")
        }

        val routes = json[PROTECTION]?.value("ExcludedIPv4Routes") as? String
        when {
            routes == null -> unknown("tailnet を対象外にしない")
            routes.lines().any { overlapsTailnet(it) } -> bad("tailnet のアドレスが対象外です")
            else -> ok("tailnet のアドレスは対象です")
        }

        val https = json[HTTPS]
        when {
            https == null -> unknown("HTTPS フィルタリングをオフ")
            https.value("HttpsFilteringEnabled") == false -> ok("HTTPS フィルタリングはオフです")
            else -> bad("HTTPS フィルタリングがオフになっていません")
        }

        val integration = json[INTEGRATION]
        when {
            integration == null -> unknown("AdGuard VPN との連携をオフ")
            integration.value("IntegrationEnabled") == false -> ok("AdGuard VPN との連携はオフです")
            else -> bad("AdGuard VPN との連携がオンです")
        }

        val automation = json[AUTOMATION]
        val pin = (automation?.value("AutomationPinCode") as? String)?.takeIf { it.isNotEmpty() }
        when {
            automation == null -> unknown("自動化")
            automation.value("AutomationEnabled") == true -> ok("自動化は有効です")
            // AdGuard makes up a password: the fixed file turns Automation on with it.
            pin != null -> bad("自動化が無効です")
            // No password to use: only the user can choose one.
            else -> items += Checks.Item(
                Checks.Level.WARN, "自動化が無効です",
                "AdGuard → 設定 → 一般設定 → 詳細設定 → 自動化",
            )
        }
        return Analysis(items, needsFix, pin)
    }

    private fun proxyIsPinohub(proxy: JSONObject, port: Int): Boolean {
        if (proxy.value("OutboundProxyEnabled") != true) return false
        val selected = proxy.value("SelectedProxyId") ?: return false
        val list = proxy.optJSONArray("OutboundProxiesList") ?: return false
        val entry = (0 until list.length()).map { list.getJSONObject(it) }
            .firstOrNull { it.value("id")?.toString() == selected.toString() } ?: return false
        return isPinohub(entry.optJSONObject("settings"), port)
    }

    private fun isPinohub(s: JSONObject?, port: Int): Boolean =
        s != null && s.optString("proxyHost") == "127.0.0.1" && s.optInt("proxyPort") == port &&
            s.optString("proxyMode") == "SOCKS5"

    /** Whether one line of AdGuard's excluded ranges (`a.b.c.d/n`, comments `//`) touches 100.64.0.0/10. */
    fun overlapsTailnet(line: String): Boolean {
        val t = line.trim()
        if (t.isEmpty() || t.startsWith("//")) return false
        val parts = t.split('/')
        val octets = parts[0].split('.').map { it.toLongOrNull() ?: return false }
        if (octets.size != 4 || octets.any { it !in 0..255 }) return false
        val bits = if (parts.size > 1) parts[1].toIntOrNull() ?: return false else 32
        if (bits !in 0..32) return false
        val addr = octets.fold(0L) { acc, o -> (acc shl 8) or o }
        val size = 1L shl (32 - bits)
        val start = addr and (size - 1).inv() and 0xffffffffL
        val end = start + size - 1
        return start <= TAILNET_END && end >= TAILNET_START
    }

    // ---- the fixed file ----

    /** The entries to replace (name -> new JSON text) so that everything [analyze] checks is fine. */
    fun fix(json: Map<String, JSONObject>, pkg: String, port: Int): Map<String, String> {
        val out = mutableMapOf<String, String>()

        json[FILTERING]?.let { f ->
            val routed = f.optJSONObject("TrafficFilteringPermissionsList") ?: JSONObject().also {
                f.put("TrafficFilteringPermissionsList", it)
            }
            if (routed.value(pkg) != false) {
                routed.put(pkg, false)
                out[FILTERING] = f.toString()
            }
        }

        json[PROXY]?.let { p ->
            if (!proxyIsPinohub(p, port)) {
                val list = p.optJSONArray("OutboundProxiesList") ?: JSONArray().also { p.put("OutboundProxiesList", it) }
                val entries = (0 until list.length()).map { list.getJSONObject(it) }
                val id = entries.firstOrNull { isPinohub(it.optJSONObject("settings"), port) }?.optInt("id")
                    ?: ((entries.maxOfOrNull { it.optInt("id") } ?: 0) + 1).also { newId ->
                        list.put(
                            JSONObject()
                                .put("id", newId)
                                .put("name", "pinohub")
                                .put(
                                    "settings",
                                    JSONObject()
                                        .put("proxyHost", "127.0.0.1")
                                        .put("proxyPort", port)
                                        .put("proxyMode", "SOCKS5")
                                        .put("username", "")
                                        .put("password", "")
                                        .put("filterDnsRequests", true)
                                        .put("trustAnyCertificate", false)
                                        .put("udpThroughSocks5Enabled", true)
                                        .put("fakeDnsEnabled", false),
                                )
                                .put("orbotIntegration", false),
                        )
                    }
                p.put("OutboundProxyEnabled", true)
                p.put("SelectedProxyId", id)
                out[PROXY] = p.toString()
            }
        }

        json[PROTECTION]?.let { p ->
            val routes = p.value("ExcludedIPv4Routes") as? String
            if (routes != null && routes.lines().any { overlapsTailnet(it) }) {
                p.put("ExcludedIPv4Routes", routes.lines().filterNot { overlapsTailnet(it) }.joinToString("\n"))
                out[PROTECTION] = p.toString()
            }
        }

        json[HTTPS]?.let { h ->
            if (h.value("HttpsFilteringEnabled") != false) {
                h.put("HttpsFilteringEnabled", false)
                out[HTTPS] = h.toString()
            }
        }

        json[INTEGRATION]?.let { i ->
            if (i.value("IntegrationEnabled") != false) {
                i.put("IntegrationEnabled", false)
                out[INTEGRATION] = i.toString()
            }
        }

        json[AUTOMATION]?.let { a ->
            val pin = (a.value("AutomationPinCode") as? String)?.takeIf { it.isNotEmpty() }
            if (pin != null && a.value("AutomationEnabled") != true) {
                a.put("AutomationEnabled", true)
                out[AUTOMATION] = a.toString()
            }
        }
        return out
    }
}
