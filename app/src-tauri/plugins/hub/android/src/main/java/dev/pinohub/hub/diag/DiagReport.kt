package dev.pinohub.hub.diag

import android.content.Context
import android.net.NetworkCapabilities
import android.os.Build
import dev.pinohub.hub.Companions
import dev.pinohub.hub.DeviceName
import dev.pinohub.hub.Hub
import dev.pinohub.hub.ProcessMemory
import dev.pinohub.hub.copy.CopyWatch
import dev.pinohub.hub.data.DataFolder
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.sync.SyncCore
import dev.pinohub.hub.tunnel.Checks
import dev.pinohub.hub.tunnel.ConfigBuilder
import dev.pinohub.hub.tunnel.CoreLogs
import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.CrashReports
import dev.pinohub.hub.tunnel.DefaultNetworkMonitor
import dev.pinohub.hub.tunnel.Diagnostics
import dev.pinohub.hub.tunnel.NetProbe
import dev.pinohub.hub.tunnel.NetState
import dev.pinohub.hub.tunnel.Recovery
import dev.pinohub.hub.tunnel.StopWatchdog
import dev.pinohub.hub.tunnel.TunnelOptions
import dev.pinohub.hub.tunnel.TunnelPaths
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.RandomAccessFile
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.concurrent.thread

/**
 * The core's part of the diagnostic report (development/diagnostics.md), in the core's process: the screen asks for
 * it through [dev.pinohub.hub.core.CoreProvider]. Everything it gives is masked ([DiagMask]); tauri-kit's report
 * masks it once more. Blocks: run off the main thread. The connection test and the external IP check are buttons of
 * their own; the report only has their last results.
 */
object DiagReport {
    private const val THIS_RUN_BYTES = 48 * 1024
    private const val PREVIOUS_RUN_BYTES = 16 * 1024
    private const val LOST_RUN_BYTES = 12 * 1024

    /** Read beyond a log's share and masked with it, so that a secret at the cut is whole when it is looked for. */
    private const val OVERLAP_BYTES = 4 * 1024

    private const val PREFS = "pinohub_diag"
    private const val CONNECTION_TEST = "connection_test"
    private const val EXTERNAL_IP = "external_ip"

    class LogPart(val title: String, val text: String)

    /** The values that must not be written anywhere. */
    fun secrets(context: Context): List<String> = runCatching {
        val s = TunnelSettings(context)
        secrets(s.options, TunnelService.runningOptions, s.adguardPassword, s.adguardVpnPassword)
    }.getOrDefault(emptyList())

    /**
     * The auth key and the passwords, of the saved and of the running settings. Not the exit's user name: a short,
     * ordinary one (`pino`, `user`) would be cut out of words all over the logs; it is masked where its key
     * (`username`) is beside it.
     */
    internal fun secrets(saved: TunnelOptions, running: TunnelOptions?, vararg passwords: String): List<String> =
        listOfNotNull(saved.authKey, saved.exitPassword, *passwords, running?.authKey, running?.exitPassword)

    /** Other control servers' URLs: what is under them is a sign-in link or alike. */
    private fun controlUrls(context: Context): List<String> = runCatching {
        listOfNotNull(TunnelSettings(context).options.controlUrl, TunnelService.runningOptions?.controlUrl)
    }.getOrDefault(emptyList())

    fun mask(context: Context, text: String): String = DiagMask.mask(text, secrets(context), controlUrls(context))

    /** Versions, settings and the connection to the server. */
    fun context(context: Context): String {
        val settings = TunnelSettings(context)
        val o = TunnelService.runningOptions ?: settings.effectiveOptions
        val sb = StringBuilder()
        sb.append("core: ${TunnelService.coreVersion()}\n")
        sb.append("data: ${DataFolder.describe(context.filesDir)}\n")
        sb.append("device: ${Build.MANUFACTURER} ${Build.MODEL}, Android ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})\n")
        sb.append("service state: ${TunnelService.state}")
        if (TunnelService.lastError.isNotEmpty()) sb.append("  lastError: ${TunnelService.lastError}")
        sb.append('\n')
        sb.append("default network: ${DefaultNetworkMonitor.defaultNetwork ?: "none"}\n")
        for (app in Companions.APPS) {
            sb.append("${app.name}: ${Companions.versionName(context, app.pkg) ?: "not installed"}\n")
        }
        sb.append("Tailscale app: ${Companions.versionName(context, Companions.TAILSCALE) ?: "not installed"}\n")
        sb.append("always-on VPN: ${runCatching { Checks.alwaysOnVpn(context) }.getOrNull() ?: "none or unknown"}\n")
        sb.append(runCatching { vpnNetworks() }.getOrElse { "VPN networks: failed (${it.javaClass.simpleName})\n" })

        sb.append("auth key: ${if (o.authKey.isEmpty()) "(empty)" else "set, ${o.authKey.length} chars"}\n")
        sb.append("hostname: ${o.hostname.ifEmpty { "(default)" }}\n")
        sb.append("control url: ${o.controlUrl.ifEmpty { "(default)" }}\n")
        sb.append("routing: ${if (o.ownVpn) "pinohub VPN" else "AdGuard"} (use AdGuard: ${settings.options.useAdguard}, AdGuard VPN: ${settings.options.exitEnabled})\n")
        sb.append("proxy port: ${o.proxyPort}\n")
        sb.append("exit: ${if (o.exitEnabled) "${o.exitHost}:${o.exitPort}, auth ${if (o.exitUser.isEmpty()) "none" else "set"}" else "off"}\n")
        sb.append("power mode: ${o.powerMode}\n")
        sb.append("excluded domains: ${o.excludedDomainList().joinToString(", ").ifEmpty { "(none)" }}\n")
        sb.append("start on boot: ${settings.startOnBoot}, want running: ${settings.wantRunning}\n")
        sb.append(runCatching { recoveryState(context) }.getOrElse { "recovery job: failed (${it.javaClass.simpleName})" }).append('\n')
        sb.append("server (push): ${serverState(settings.serverUrl)}")
        // Pinohub Sync: states and counts, no names and no paths
        SyncCore.diagnose(context)?.takeIf { it.isNotBlank() }?.let {
            sb.append("\nsync (mobile data: ${settings.syncMobile}):\n").append(it.trimEnd())
        }
        return mask(context, sb.toString())
    }

    /** Where the report is sent: the server, through the local proxy while the core runs (as the push connection goes). */
    fun route(context: Context): Triple<String, String?, String> {
        val s = TunnelSettings(context)
        val proxy = if (TunnelService.state == CoreState.Running) {
            "socks5h://127.0.0.1:${(TunnelService.runningOptions ?: s.effectiveOptions).proxyPort}"
        } else {
            null
        }
        return Triple(s.serverUrl, proxy, DeviceName.shown(context))
    }

    /** One section of the report by its title; null when there is nothing to say. */
    fun section(context: Context, name: String): String? {
        val text = when (name) {
            "Pinohub Clip" -> CopyWatch.describe(context)
            "processes and memory" -> ProcessMemory.render(ProcessMemory.read(context), context.packageName)
            "device and networks" -> NetState.describe(context)
            "status" ->
                if (TunnelService.state != CoreState.Running) {
                    null
                } else {
                    render(Diagnostics.status(TunnelService.runningOptions ?: TunnelSettings(context).effectiveOptions))
                }
            "threads" ->
                // Stuck in "stopping" / "starting": where the threads wait shows which call does not return
                if (TunnelService.state == CoreState.Stopping || TunnelService.state == CoreState.Starting) {
                    "the core is ${TunnelService.state}\n${StopWatchdog.threadDump()}"
                } else {
                    null
                }
            "config (secrets masked)" -> {
                val o = TunnelService.runningOptions ?: TunnelSettings(context).effectiveOptions
                ConfigBuilder.mask(ConfigBuilder.build(TunnelPaths.of(context.filesDir), o, Build.MODEL))
            }
            "connection test" -> prefs(context).getString(CONNECTION_TEST, null) ?: "(not run yet)"
            "external IP" -> prefs(context).getString(EXTERNAL_IP, null) ?: "(not checked yet)"
            else -> null
        }
        return text?.let { mask(context, it) }
    }

    /** The core's logs: this run, the one before, and the runs that ended unexpectedly. */
    fun logs(context: Context): List<LogPart> {
        val paths = TunnelPaths.of(context.filesDir)
        val secrets = secrets(context)
        val controlUrls = controlUrls(context)
        val hide = { text: String -> DiagMask.mask(text, secrets, controlUrls) }
        val parts = mutableListOf<LogPart>()
        tail(paths.log, THIS_RUN_BYTES, hide)?.let { parts += LogPart("core log: this run", it) }
        tail(CoreLogs.previous(paths, TunnelPaths.leftBehind(context.filesDir)), PREVIOUS_RUN_BYTES, hide)
            ?.let { parts += LogPart("core log: previous run", it) }
        // The last words of a run that was killed or ended itself (its time is the last line written)
        val fmt = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US)
        for (file in CoreLogs.lost(paths)) {
            tail(file, LOST_RUN_BYTES, hide)?.let {
                parts += LogPart("core log: a run that ended unexpectedly (last line written ${fmt.format(Date(file.lastModified()))})", it)
            }
        }
        return parts
    }

    /**
     * The end of [file], about [maxBytes], masked before it is cut (a secret cut in half would not be known). Null
     * when there is nothing.
     */
    internal fun tail(file: File, maxBytes: Int, mask: (String) -> String): String? {
        if (!file.isFile || file.length() == 0L) return null
        return runCatching {
            RandomAccessFile(file, "r").use { raf ->
                val len = raf.length()
                val start = (len - maxBytes - OVERLAP_BYTES).coerceAtLeast(0)
                raf.seek(start)
                val bytes = ByteArray((len - start).toInt())
                raf.readFully(bytes)
                // A log emptied while the core writes it starts with NULs
                var text = String(bytes, Charsets.UTF_8).trimStart('\u0000')
                if (start > 0) text = text.substringAfter('\n')
                text = mask(text).trimEnd()
                when {
                    text.length > maxBytes -> "(…cut)\n" + text.takeLast(maxBytes).substringAfter('\n')
                    start > 0 -> "(…cut)\n$text"
                    else -> text
                }
            }
        }.getOrElse { "(read failed: ${it.javaClass.simpleName})" }.ifEmpty { null }
    }

    /** The Go core's last words of earlier runs, for the report's crash section. */
    fun crash(context: Context): List<String> =
        CrashReports.render(TunnelPaths.of(context.filesDir).crashReports) { mask(context, it) }
            ?.let { listOf("core crash reports (the Go core's last words, newest first): $it") }
            ?: emptyList()

    /**
     * The connection test: what "no connection" breaks on each network (NetProbe), whether AdGuard VPN takes this
     * device when it is used, and, while the core runs, a request through the Pinohub proxy. Takes some seconds. The
     * whole result is kept for the report; returns what the screen shows, `{ ok, checked, failed }`
     * ([NetProbe.summary]).
     */
    fun runConnectionTest(context: Context): JSONObject {
        val o = TunnelService.runningOptions ?: TunnelSettings(context).effectiveOptions
        var summary: NetProbe.Summary? = null
        val result = runCatching {
            var proxy: NetProbe.Outcome? = null
            // Beside the other tests: it may take as long as they do
            val viaProxy = if (TunnelService.state == CoreState.Running) {
                thread(name = "pinohub-netprobe-proxy") { proxy = NetProbe.throughProxy(o.proxyPort) }
            } else {
                null
            }
            val adguardVpn = if (o.exitEnabled) Checks.probeExit(o) else null
            val paths = NetProbe.run(NetState.paths())
            viaProxy?.join()
            summary = NetProbe.summary(paths, adguardVpn?.let { it.level == Checks.Level.OK }, proxy)
            buildString {
                adguardVpn?.let { append("AdGuard VPN: [${it.level.code}] ${it.what}\n") }
                proxy?.let { append("through the Pinohub proxy (${NetProbe.PROXY_HOST}): $it\n") }
                append(NetProbe.render(paths))
            }
        }.getOrElse { "failed: ${it.javaClass.simpleName}" }
        keep(context, CONNECTION_TEST, "=> lines first. Run at ${now()}\n$result")
        return JSONObject()
            .put("ok", summary?.ok == true)
            .put("checked", JSONArray(summary?.checked.orEmpty()))
            .put("failed", JSONArray(summary?.failed.orEmpty()))
    }

    fun keepExternalIp(context: Context, viaProxy: String, direct: String) {
        keep(context, EXTERNAL_IP, "checked at ${now()}\nthrough pinohub: $viaProxy\nthis app's own network: $direct")
    }

    /** The delete button: the core's logs, its crash reports and the kept test results. */
    fun clear(context: Context) {
        val paths = TunnelPaths.of(context.filesDir)
        paths.prevLog.delete()
        for (n in 1..CoreLogs.KEEP) paths.lostLog(n).delete()
        // A running core keeps writing it: emptied, not removed
        if (paths.log.isFile) runCatching { RandomAccessFile(paths.log, "rw").use { it.setLength(0) } }
        paths.crashReports.listFiles()?.forEach { it.deleteRecursively() }
        // The old folder's files stay after the move: its logs and crash reports go too
        TunnelPaths.leftBehind(context.filesDir)?.let { CoreLogs.delete(it) }
        prefs(context).edit().clear().apply()
    }

    private fun prefs(context: Context) = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    private fun keep(context: Context, key: String, value: String) {
        prefs(context).edit().putString(key, mask(context, value)).apply()
    }

    private fun now() = SimpleDateFormat("yyyy-MM-dd HH:mm:ss Z", Locale.US).format(Date())

    /** The job that starts the service again when it should run and does not ([Recovery]). */
    private fun recoveryState(context: Context): String {
        val fmt = SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.US)
        val store = Recovery.Prefs(context)
        val sb = StringBuilder("recovery job: ${if (Recovery.isScheduled(context)) "scheduled, every ${Recovery.PERIOD_MS / 60_000} min" else "not scheduled"}")
        sb.append(if (store.lastRunAt > 0) "; last run ${fmt.format(Date(store.lastRunAt))}: ${store.lastRun}" else "; has not run yet")
        if (store.lastStartAt > 0) sb.append("; last start by it ${fmt.format(Date(store.lastStartAt))}")
        sb.append("; battery optimization ${if (batteryOptimized(context)) "ON (the system may refuse a start from the background)" else "off"}")
        return sb.toString()
    }

    private fun batteryOptimized(context: Context): Boolean =
        runCatching { !context.getSystemService(android.os.PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName) }.getOrDefault(false)

    /** The connection to 3pino Works Server (the push client): address, state, why it failed. */
    private fun serverState(url: String): String {
        if (url.isEmpty()) return "no server set"
        val err = PushClient.error
        return "$url, ${PushClient.state.name.lowercase()}" +
            (if (PushClient.login.isNotEmpty()) ", as ${PushClient.login}" else "") +
            (if (err.isNotEmpty()) ", last error: $err" else "")
    }

    /** The VPN networks this app can see (interface, routes) and whether its own traffic is in one. */
    private fun vpnNetworks(): String {
        val cm = Hub.connectivity
        val sb = StringBuilder()
        val own = cm.activeNetwork?.let { cm.getNetworkCapabilities(it) }
        sb.append("own network: ${if (own?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) "VPN" else "not VPN"}\n")
        @Suppress("DEPRECATION")
        val vpns = cm.allNetworks.filter { cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true }
        if (vpns.isEmpty()) sb.append("VPN networks: none\n")
        for (n in vpns) {
            val lp = cm.getLinkProperties(n)
            val routes = lp?.routes.orEmpty().map { it.destination.toString() }
            sb.append("VPN network: ${lp?.interfaceName ?: "?"}, ${routes.size} routes: ${routes.take(12).joinToString(" ")}")
            if (routes.size > 12) sb.append(" …")
            sb.append('\n')
        }
        return sb.toString()
    }

    private fun render(s: Diagnostics.Status): String {
        val sb = StringBuilder()
        for (c in s.checks) {
            sb.append("[${c.level.code}] ${c.what}\n")
            if (c.fix.isNotEmpty()) sb.append("    -> ${c.fix}\n")
        }
        val ts = s.tailscale
        if (ts.error.isNotEmpty()) {
            sb.append("Tailscale: no status (${ts.error})\n")
            return sb.toString().trimEnd()
        }
        sb.append("Tailscale: ${ts.stateText.ifEmpty { "starting" }}\n")
        if (ts.network.isNotEmpty()) sb.append("  tailnet: ${ts.network}\n")
        if (ts.selfIps.isNotEmpty()) sb.append("  this device: ${ts.selfName} ${ts.selfIps.joinToString(" ")}\n")
        if (ts.authUrl.isNotEmpty()) sb.append("  sign-in needed\n")
        ts.health.forEach { sb.append("  ! $it\n") }
        if (ts.peers.isNotEmpty()) {
            sb.append("  peers (${ts.peers.count { it.online }}/${ts.peers.size} online):\n")
            ts.peers.take(15).forEach { sb.append("   ${if (it.online) "*" else "-"} ${it.name} · ${it.path} · ${it.ip}\n") }
        }
        return sb.toString().trimEnd()
    }
}
