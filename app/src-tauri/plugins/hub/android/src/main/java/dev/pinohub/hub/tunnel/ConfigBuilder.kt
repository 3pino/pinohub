package dev.pinohub.hub.tunnel

import dev.pinohub.hub.data.DataFolder
import dev.pinohub.hub.share.ShareRules
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Where the core keeps its files: in the unified folder, or in `files/tunnel/` as the versions before did (until the
 * files were moved; see [DataFolder]). [of] gives the one in use.
 */
class TunnelPaths private constructor(
    /** libbox's own folder: its socket, the config it was given (with the auth key) and its crash reports. */
    val base: File,
    private val logs: File,
    val tailscaleState: File,
    /** Exists while a core runs; found at the next start, that run did not stop cleanly (see [CoreLogs]). */
    val running: File,
) {
    /** The old folder. */
    constructor(filesDir: File) : this(
        File(filesDir, "tunnel"),
        File(filesDir, "tunnel"),
        File(filesDir, "tunnel/tailscale"),
        File(filesDir, "tunnel/core.running"),
    )

    val temp = File(base, "tmp")

    /** The nodes which may reach the port of mouse and keyboard sharing (see [ShareRules]). */
    val shareRules = File(base, "share-rules.json")
    val log = File(logs, "core.log")
    val prevLog = File(logs, "core.prev.log")

    /** The log of a run that ended unexpectedly; 1 is the newest. */
    fun lostLog(n: Int) = File(logs, "core.lost.$n.log")

    /** The Go core's crash output of earlier runs, one folder each (libbox archives it at the next setup; see [CrashReports]). */
    val crashReports = File(base, "crash_reports")

    /** The crash output not yet archived (libbox names it after `crashReportSource`). */
    val crashOutput = File(base, "CrashReport-pinohub.log")

    fun makeDirs() {
        listOfNotNull(base, temp, log.parentFile, running.parentFile).forEach { it.mkdirs() }
    }

    companion object {
        fun unified(root: File) = TunnelPaths(
            File(root, "secrets/libbox"),
            File(root, "logs"),
            File(root, "secrets/tailscale-state"),
            File(root, "local/core.running"),
        )

        fun of(filesDir: File) =
            if (DataFolder.moved(filesDir)) unified(DataFolder.root(filesDir)) else TunnelPaths(filesDir)

        /** The old folder once the files moved: its logs stay there. Null while it is the one in use. */
        fun leftBehind(filesDir: File) = if (DataFolder.moved(filesDir)) TunnelPaths(filesDir) else null
    }
}

/**
 * Builds the sing-box config from [TunnelOptions]. The shape is fixed (development/tunnel.md):
 *
 *   mixed inbound 127.0.0.1:<port>   ->  AdGuard's outbound proxy points here
 *   tun inbound (no AdGuard only)    ->  pinohub is the VPN itself
 *   tailscale endpoint "ts"          ->  userspace tailnet node
 *   exit outbound (SOCKS5)           ->  AdGuard VPN in SOCKS5 mode
 *
 * Without AdGuard the VPN carries everything when there is an exit (AdGuard VPN must stay
 * outside it), and only the tailnet otherwise (like Tailscale's app). Its DNS is always
 * pinohub's, so tailnet names resolve.
 *
 * DNS that passes through pinohub (AdGuard's upstream queries, plain UDP) is answered by
 * pinohub: tailnet names by the tailnet, the rest by DNS over HTTPS through AdGuard VPN.
 * AdGuard VPN's SOCKS5 loses many UDP replies, and each lost one costs AdGuard 5 s.
 *
 * Rule order matters: what arrives from the tailnet for the proxy is refused first, and the rest is
 * let through to the services that peers connect to (KDE Connect).
 */
object ConfigBuilder {
    const val TAG_IN = "in"
    const val TAG_TUN = "tun"
    const val TAG_TS = "ts"
    const val TAG_TS_DNS = "ts-dns"
    const val TAG_DIRECT = "direct"
    const val TAG_EXIT = "exit"
    const val TAG_REMOTE_DNS = "remote"
    const val TAG_SHARE = "pinohub-share"

    /** AdGuard DNS without filtering (what AdGuard itself uses behind a proxy); AdGuard filters locally. */
    private const val REMOTE_DNS_IP = "94.140.14.140"
    private const val REMOTE_DNS_NAME = "unfiltered.adguard-dns.com"

    val TAILNET_CIDRS = listOf("100.64.0.0/10", "fd7a:115c:a1e0::/48")

    /** Linux's default, for where the OS's own range cannot be read. */
    val DEFAULT_LOCAL_PORTS = 32768..60999

    /** The ports the OS assigns to a socket that asks for none. */
    fun localPorts(file: File = File("/proc/sys/net/ipv4/ip_local_port_range")): IntRange {
        val ends = runCatching { file.readText().trim().split(Regex("\\s+")).map(String::toInt) }.getOrNull()
        if (ends?.size != 2) return DEFAULT_LOCAL_PORTS
        val (first, last) = ends
        return if (first in 1..last && last <= 65535) first..last else DEFAULT_LOCAL_PORTS
    }

    fun build(
        paths: TunnelPaths,
        o: TunnelOptions,
        deviceModel: String?,
        allowTun: Boolean = true,
        localPorts: IntRange = localPorts(),
    ): String {
        val root = JSONObject()
        val hasTun = o.ownVpn && allowTun

        root.put(
            "log",
            JSONObject()
                .put("level", "info")
                .put("timestamp", true)
                .put("output", paths.log.path),
        )

        root.put("dns", dns(o, hasTun))
        val inbounds = JSONArray().put(
            JSONObject()
                .put("type", "mixed")
                .put("tag", TAG_IN)
                .put("listen", "127.0.0.1")
                .put("listen_port", o.proxyPort),
        )
        if (hasTun) inbounds.put(tun(o))
        root.put("inbounds", inbounds)
        root.put("endpoints", JSONArray().put(tailscale(paths, o, deviceModel)))

        val outbounds = JSONArray()
        outbounds.put(JSONObject().put("type", "direct").put("tag", TAG_DIRECT))
        if (o.exitEnabled) {
            val exit = JSONObject()
                .put("type", "socks")
                .put("tag", TAG_EXIT)
                .put("server", o.exitHost)
                .put("server_port", o.exitPort)
                .put("version", "5")
            if (o.exitUser.isNotEmpty()) {
                exit.put("username", o.exitUser).put("password", o.exitPassword)
            }
            outbounds.put(exit)
        }
        root.put("outbounds", outbounds)
        root.put("route", route(paths, o, hasTun, localPorts))
        return root.toString(2)
    }

    fun mask(config: String): String =
        config.replace(Regex("(\"(?:auth_key|password|username)\"\\s*:\\s*\")[^\"]*(\")"), "$1***$2")

    fun defaultHostname(deviceModel: String?): String {
        val model = (deviceModel ?: "").lowercase()
            .replace(Regex("[^a-z0-9]+"), "-")
            .trim('-')
        return "pinohub-$model".trimEnd('-').take(63)
    }

    private fun tailscale(paths: TunnelPaths, o: TunnelOptions, deviceModel: String?): JSONObject {
        val ts = JSONObject()
            .put("type", "tailscale")
            .put("tag", TAG_TS)
            .put("state_directory", paths.tailscaleState.path)
            .put("hostname", o.hostname.ifEmpty { defaultHostname(deviceModel) })
            .put("disable_taildrop", true)
            // The option name comes from the patch (core/patches/sing-box-lx), written for neptuel.
            .put("neptuel_power_mode", o.powerMode)
        if (o.authKey.isNotEmpty()) ts.put("auth_key", o.authKey)
        if (o.controlUrl.isNotEmpty()) ts.put("control_url", o.controlUrl)
        return ts
    }

    /** pinohub's own VPN. The app itself is left out of it in TunnelService.openTun. */
    private fun tun(o: TunnelOptions): JSONObject {
        val tun = JSONObject()
            .put("type", "tun")
            .put("tag", TAG_TUN)
            .put("address", JSONArray().put(TUN_ADDRESS_4).put(TUN_ADDRESS_6))
            .put("auto_route", true)
            // Not the default (system for TCP): its listener is a socket of this app, and this app is left
            // out of the VPN, so its replies to the TUN address went to the mobile network and every
            // TCP connection through the TUN hung. gVisor answers inside the core, with no socket.
            .put("stack", "gvisor")
        if (o.exitEnabled) {
            // Everything; AdGuard VPN's own traffic must not come back into it.
            tun.put("exclude_package", JSONArray().put(ADGUARD_VPN_PACKAGE))
        } else {
            // Include the TUN subnets so Android routes DNS queries to 172.19.0.2 / ::2
            // into the TUN instead of dropping them outside the tailnet-only route.
            val routes = JSONArray()
            TAILNET_CIDRS.forEach { routes.put(it) }
            TUN_ROUTES.forEach { routes.put(it) }
            tun.put("route_address", routes)
        }
        return tun
    }

    const val TUN_ADDRESS_4 = "172.19.0.1/30"
    const val TUN_ADDRESS_6 = "fdfe:dcba:9876::1/126"
    val TUN_ROUTES = listOf("172.19.0.0/30", "fdfe:dcba:9876::/126")
    private const val ADGUARD_VPN_PACKAGE = "com.adguard.vpn"

    private fun dns(o: TunnelOptions, hasTun: Boolean): JSONObject {
        val servers = JSONArray()
            .put(JSONObject().put("type", "local").put("tag", "local"))
            .put(
                JSONObject()
                    .put("type", "tailscale")
                    .put("tag", TAG_TS_DNS)
                    .put("endpoint", TAG_TS),
            )
        val rules = JSONArray()
            .put(
                JSONObject()
                    .put("preferred_by", JSONArray().put(TAG_TS_DNS))
                    .put("server", TAG_TS_DNS),
            )
        // Queries of the apps (hijacked from AdGuard or the VPN) leave through AdGuard VPN, over TCP.
        // pinohub's own lookups (Tailscale's servers) keep the local resolver.
        if (o.exitEnabled) {
            servers.put(
                JSONObject()
                    .put("type", "https")
                    .put("tag", TAG_REMOTE_DNS)
                    .put("server", REMOTE_DNS_IP)
                    .put("tls", JSONObject().put("enabled", true).put("server_name", REMOTE_DNS_NAME))
                    .put("detour", TAG_EXIT),
            )
            val inbounds = JSONArray().put(TAG_IN)
            if (hasTun) inbounds.put(TAG_TUN)
            rules.put(
                JSONObject()
                    .put("inbound", inbounds)
                    .put("server", TAG_REMOTE_DNS),
            )
        }
        return JSONObject()
            .put("servers", servers)
            .put("rules", rules)
            .put("final", "local")
    }

    private fun route(paths: TunnelPaths, o: TunnelOptions, hasTun: Boolean, localPorts: IntRange): JSONObject {
        val rules = JSONArray()

        // The proxy is for the apps of this device, not for the tailnet. This has to come before the
        // rule that lets the tailnet's connections through.
        rules.put(
            JSONObject()
                .put("inbound", JSONArray().put(TAG_TS))
                .put("port", JSONArray().put(o.proxyPort))
                .put("action", "reject"),
        )
        // The same for its UDP: the OS picks those ports, so the whole range is refused, which is
        // wider than needed (development/tunnel.md says when this can go).
        rules.put(
            JSONObject()
                .put("inbound", JSONArray().put(TAG_TS))
                .put("network", JSONArray().put("udp"))
                .put("port_range", JSONArray().put("${localPorts.first}:${localPorts.last}"))
                .put("action", "reject"),
        )

        // The port of mouse and keyboard sharing takes the approved nodes only: the core rewrites their
        // destination to 127.0.0.1, so the listener cannot tell where a connection came from. Without the file of
        // the allowed addresses nobody is let in (and a core would not start with a rule set which has no file).
        val allow = paths.shareRules.isFile
        if (allow) {
            rules.put(
                JSONObject()
                    .put("inbound", JSONArray().put(TAG_TS))
                    .put("rule_set", JSONArray().put(TAG_SHARE))
                    .put("action", "route")
                    .put("outbound", TAG_DIRECT),
            )
        }
        rules.put(
            JSONObject()
                .put("inbound", JSONArray().put(TAG_TS))
                .put("port", JSONArray().put(ShareRules.PORT))
                .put("action", "reject"),
        )

        // Connections that arrive from the tailnet (the endpoint rewrites the destination
        // to 127.0.0.1) must reach local apps such as KDE Connect. Without this they would
        // fall through to the exit and die silently.
        rules.put(
            JSONObject()
                .put("inbound", JSONArray().put(TAG_TS))
                .put("action", "route")
                .put("outbound", TAG_DIRECT),
        )

        // Learn domains from TLS/HTTP when the client (AdGuard) sends bare IPs, so that
        // domain exclusions work.
        val local = JSONArray().put(TAG_IN)
        if (hasTun) local.put(TAG_TUN)
        rules.put(
            JSONObject()
                .put("inbound", local)
                .put("action", "sniff"),
        )
        // The VPN's DNS server (a private address) is pinohub: answer it here.
        if (hasTun) {
            rules.put(
                JSONObject()
                    .put("inbound", JSONArray().put(TAG_TUN))
                    .put("protocol", "dns")
                    .put("action", "hijack-dns"),
            )
        }

        // The names and addresses the node claims: machines and subnets
        rules.put(
            JSONObject()
                .put("preferred_by", JSONArray().put(TAG_TS))
                .put("action", "resolve")
                .put("server", TAG_TS_DNS),
        )
        rules.put(
            JSONObject()
                .put("preferred_by", JSONArray().put(TAG_TS))
                .put("action", "route")
                .put("outbound", TAG_TS),
        )
        val cidrs = JSONArray()
        TAILNET_CIDRS.forEach { cidrs.put(it) }
        rules.put(
            JSONObject()
                .put("ip_cidr", cidrs)
                .put("action", "route")
                .put("outbound", TAG_TS),
        )

        // A DNS server on the LAN stays local too: local names
        rules.put(
            JSONObject()
                .put("ip_is_private", true)
                .put("action", "route")
                .put("outbound", TAG_DIRECT),
        )

        // Public DNS servers (AdGuard's upstream): answered by pinohub (see the class comment).
        rules.put(
            JSONObject()
                .put("protocol", "dns")
                .put("action", "hijack-dns"),
        )

        val excluded = o.excludedDomainList()
        if (excluded.isNotEmpty()) {
            val suffixes = JSONArray()
            excluded.forEach { suffixes.put(it) }
            rules.put(
                JSONObject()
                    .put("domain_suffix", suffixes)
                    .put("action", "route")
                    .put("outbound", TAG_DIRECT),
            )
        }

        val route = JSONObject()
            .put("rules", rules)
            .put("final", if (o.exitEnabled) TAG_EXIT else TAG_DIRECT)
            .put("auto_detect_interface", true)
            .put("default_domain_resolver", "local")
        if (allow) {
            route.put(
                "rule_set",
                JSONArray().put(
                    JSONObject()
                        .put("type", "local")
                        .put("tag", TAG_SHARE)
                        .put("format", "source")
                        .put("path", paths.shareRules.path),
                ),
            )
        }
        return route
    }
}
