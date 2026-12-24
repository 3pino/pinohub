package dev.pinohub.hub.tunnel

import android.content.Context
import android.net.NetworkCapabilities
import android.os.Build
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.pinohub.hub.Hub
import dev.pinohub.hub.ProcessMemory
import dev.pinohub.hub.copy.CopyWatch
import dev.pinohub.hub.push.PushClient
import java.io.File
import java.io.RandomAccessFile
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * One text block with everything needed to diagnose a problem: versions, settings (secrets
 * masked), live status, the running config, the hub log and the core log. Meant to be copied
 * with one tap and pasted in one piece. Blocks: run off the main thread.
 */
object Report {

    /** Takes a while when the connection is bad (every test waits its time out); [ReportProgress] tells how far it is. */
    fun build(context: Context, withInternetTest: Boolean): String {
        val specs = if (withInternetTest) runCatching { NetState.paths() }.getOrDefault(emptyList()) else emptyList()
        // Steps: the device, the server, (the tests, one step for each test), the status, the config and logs
        ReportProgress.begin(total = 4 + (if (withInternetTest) 1 + specs.size * NetProbe.TESTS_PER_PATH else 0), label = "情報を集めています")
        try {
            return buildText(context, withInternetTest, specs)
        } finally {
            ReportProgress.end()
        }
    }

    private fun buildText(context: Context, withInternetTest: Boolean, specs: List<NetProbe.PathSpec>): String {
        val settings = TunnelSettings(context)
        val o = TunnelService.runningOptions ?: settings.effectiveOptions
        val paths = TunnelPaths(context.filesDir)
        val sb = StringBuilder()

        fun section(title: String) {
            sb.append("\n===== ").append(title).append(" =====\n")
        }

        sb.append("pinohub report ")
            .append(SimpleDateFormat("yyyy-MM-dd HH:mm:ss Z", Locale.US).format(Date()))
            .append('\n')

        section("app")
        sb.append("version: ${Hub.versionName()}\n")
        sb.append("core: ${TunnelService.coreVersion()}\n")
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
        sb.append(vpnNetworks())

        // The core and the screen run in separate processes: how much each holds now
        section("processes and memory")
        sb.append(runCatching { ProcessMemory.render(ProcessMemory.read(context), context.packageName) }.getOrElse { "failed: ${it.message}" }).append('\n')

        section("settings")
        sb.append("auth key: ${if (o.authKey.isEmpty()) "(empty)" else "set, ${o.authKey.length} chars"}\n")
        sb.append("hostname: ${o.hostname.ifEmpty { "(default)" }}\n")
        sb.append("control url: ${o.controlUrl.ifEmpty { "(default)" }}\n")
        sb.append("routing: ${if (o.ownVpn) "pinohub VPN" else "AdGuard"} (use AdGuard: ${settings.options.useAdguard}, AdGuard VPN: ${settings.options.exitEnabled})\n")
        sb.append("proxy port: ${o.proxyPort}\n")
        sb.append("exit: ${if (o.exitEnabled) "${o.exitHost}:${o.exitPort}, auth ${if (o.exitUser.isEmpty()) "none" else "user set"}" else "off"}\n")
        sb.append("power mode: ${o.powerMode}\n")
        sb.append("excluded domains: ${o.excludedDomainList().joinToString(", ").ifEmpty { "(none)" }}\n")
        sb.append("start on boot: ${settings.startOnBoot}, want running: ${settings.wantRunning}\n")
        sb.append(recoveryState(context))

        ReportProgress.advance("デバイスとネットワークの状態を読んでいます")
        section("device and networks")
        sb.append(runCatching { NetState.describe(context) }.getOrElse { "failed: ${it.message}" }).append('\n')

        ReportProgress.advance("サーバーへの接続を確認しています")
        section("server (push)")
        sb.append(serverState(context)).append('\n')

        // Why each copy was or was not sent is in the hub log (CopyWatch, CopyReader)
        section("Pinohub Clip")
        sb.append(runCatching { CopyWatch.describe(context) }.getOrElse { "failed: ${it.message}" }).append('\n')

        if (withInternetTest) {
            ReportProgress.advance("通信を試しています")
            // The same tests on every path: where "no connection" breaks (the network, the VPN, DNS, HTTPS)
            section("connection tests (read the => lines first)")
            sb.append(
                runCatching {
                    val proxy = if (TunnelService.state == CoreState.Running) "pinohub proxy: ${NetProbe.proxyListening(o.proxyPort)}\n" else ""
                    proxy + NetProbe.render(NetProbe.run(specs) { ReportProgress.advance() })
                }.getOrElse { "failed: ${it.message}" },
            ).append('\n')
        }

        ReportProgress.advance("接続の状態を読んでいます")
        if (TunnelService.state == CoreState.Running) {
            section("status")
            sb.append(runCatching { render(Diagnostics.status(o)) }.getOrElse { "failed: ${it.message}" }).append('\n')
            if (withInternetTest) {
                section("internet test")
                sb.append(
                    runCatching {
                        val (via, direct) = Diagnostics.testInternet(o)
                        "Public IP\n  through pinohub: $via\n  this app's own network: $direct"
                    }.getOrElse { "failed: ${it.message}" },
                ).append('\n')
            }
        }

        section("why the process ended before (newest first)")
        sb.append(ExitReasons.report(Hub.context)).append('\n')

        if (TunnelService.state == CoreState.Stopping || TunnelService.state == CoreState.Starting) {
            // Stuck in "stopping" / "starting": where the threads wait shows which call does not return
            section("threads (the core is ${TunnelService.state})")
            sb.append(StopWatchdog.threadDump()).append('\n')
        }

        ReportProgress.advance("設定とログを集めています")
        section("config (secrets masked)")
        sb.append(
            runCatching { ConfigBuilder.mask(ConfigBuilder.build(paths, o, Build.MODEL)) }
                .getOrElse { "failed: ${it.message}" },
        ).append('\n')

        CrashReports.render(paths.crashReports)?.let {
            section("core crash reports (the Go core's last words, newest first)")
            sb.append(it).append('\n')
        }

        section("hub log (newest last)")
        sb.append(AppLog.file()?.let { tail(it, 24_000) } ?: "(no log)").append('\n')

        section("core log: this run")
        sb.append(tail(paths.log, 48_000)).append('\n')

        if (paths.prevLog.length() > 0) {
            section("core log: previous run")
            sb.append(tail(paths.prevLog, 16_000)).append('\n')
        }

        // The last words of a run that was killed or ended itself (its time is the last line written)
        val lostFmt = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US)
        for (f in CoreLogs.lost(paths)) {
            section("core log: a run that ended unexpectedly (last line written ${lostFmt.format(Date(f.lastModified()))})")
            sb.append(tail(f, 12_000)).append('\n')
        }
        return sb.toString()
    }

    /** The job that starts the service again when it should run and does not ([Recovery]). */
    private fun recoveryState(context: Context): String {
        val fmt = SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.US)
        val store = Recovery.Prefs(context)
        val sb = StringBuilder("recovery job: ${if (Recovery.isScheduled(context)) "scheduled, every ${Recovery.PERIOD_MS / 60_000} min" else "not scheduled"}")
        sb.append(if (store.lastRunAt > 0) "; last run ${fmt.format(Date(store.lastRunAt))}: ${store.lastRun}" else "; has not run yet")
        if (store.lastStartAt > 0) sb.append("; last start by it ${fmt.format(Date(store.lastStartAt))}")
        sb.append("; battery optimization ${if (batteryOptimized(context)) "ON (the system may refuse a start from the background)" else "off"}\n")
        return sb.toString()
    }

    private fun batteryOptimized(context: Context): Boolean =
        runCatching { !context.getSystemService(android.os.PowerManager::class.java).isIgnoringBatteryOptimizations(context.packageName) }.getOrDefault(false)

    /** The connection to 3pino Works Server (the push client): address, state, why it failed. */
    private fun serverState(context: Context): String {
        val url = TunnelSettings(context).serverUrl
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

    fun tail(file: File, maxBytes: Int): String {
        if (!file.exists()) return "(no file)"
        return runCatching {
            RandomAccessFile(file, "r").use { raf ->
                val len = raf.length()
                val start = (len - maxBytes).coerceAtLeast(0)
                raf.seek(start)
                val bytes = ByteArray((len - start).toInt())
                raf.readFully(bytes)
                val text = String(bytes, Charsets.UTF_8)
                (if (start > 0) "(…cut)\n" + text.substringAfter('\n') else text).trimEnd()
            }
        }.getOrElse { "(read failed: ${it.message})" }.ifEmpty { "(empty)" }
    }
}
