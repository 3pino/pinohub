package dev.pinohub.hub.tunnel

import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/** Where the core keeps its files (under the app's files dir). */
class TunnelPaths(filesDir: File) {
    val base = File(filesDir, "tunnel")
    val temp = File(base, "tmp")
    val log = File(base, "core.log")
    val prevLog = File(base, "core.prev.log")
    val tailscaleState = File(base, "tailscale")

    /** Go crashes and panics (Libbox.setup's crashReportSource). */
    val crashReport = File(base, "CrashReport-pinohub.log")
}

/**
 * Builds the sing-box config from [TunnelOptions]. The shape is fixed (docs/tunnel.md):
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
 * Rule order matters; the first one is what makes services that peers connect to (KDE Connect,
 * pinohub's own link later) reachable.
 */
object ConfigBuilder {
    const val TAG_IN = "in"
    const val TAG_TUN = "tun"
    const val TAG_TS = "ts"
    const val TAG_TS_DNS = "ts-dns"
    const val TAG_DIRECT = "direct"
    const val TAG_EXIT = "exit"

    val TAILNET_CIDRS = listOf("100.64.0.0/10", "fd7a:115c:a1e0::/48")

    fun build(paths: TunnelPaths, o: TunnelOptions, deviceModel: String?): String {
        val root = JSONObject()

        root.put(
            "log",
            JSONObject()
                .put("level", "info")
                .put("timestamp", true)
                .put("output", paths.log.path),
        )

        root.put("dns", dns())
        val inbounds = JSONArray().put(
            JSONObject()
                .put("type", "mixed")
                .put("tag", TAG_IN)
                .put("listen", "127.0.0.1")
                .put("listen_port", o.proxyPort),
        )
        if (o.ownVpn) inbounds.put(tun(o))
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
        root.put("route", route(o))
        return root.toString(2)
    }

    /** The config with secrets replaced by `***` (for the report). */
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
        if (o.exitEnabled) {
            // Everything; AdGuard VPN's own traffic must not come back into it.
            tun.put("exclude_package", JSONArray().put(ADGUARD_VPN_PACKAGE))
        } else {
            val routes = JSONArray()
            TAILNET_CIDRS.forEach { routes.put(it) }
            tun.put("route_address", routes)
        }
        return tun
    }

    const val TUN_ADDRESS_4 = "172.19.0.1/30"
    const val TUN_ADDRESS_6 = "fdfe:dcba:9876::1/126"
    private const val ADGUARD_VPN_PACKAGE = "com.adguard.vpn"

    private fun dns(): JSONObject {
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
        return JSONObject()
            .put("servers", servers)
            .put("rules", rules)
            .put("final", "local")
    }

    private fun route(o: TunnelOptions): JSONObject {
        val rules = JSONArray()

        // 1. Connections that arrive from the tailnet (the endpoint rewrites the destination
        //    to 127.0.0.1) must reach local apps such as KDE Connect. Without this they would
        //    fall through to the exit and die silently.
        rules.put(
            JSONObject()
                .put("inbound", JSONArray().put(TAG_TS))
                .put("action", "route")
                .put("outbound", TAG_DIRECT),
        )

        // 2. Learn domains from TLS/HTTP when the client (AdGuard) sends bare IPs, so that
        //    domain exclusions work.
        val local = JSONArray().put(TAG_IN)
        if (o.ownVpn) local.put(TAG_TUN)
        rules.put(
            JSONObject()
                .put("inbound", local)
                .put("action", "sniff"),
        )
        // The VPN's DNS server is pinohub: answer it here (tailnet names, then the local resolver).
        if (o.ownVpn) {
            rules.put(
                JSONObject()
                    .put("protocol", "dns")
                    .put("action", "hijack-dns"),
            )
        }

        // 3. Tailnet: names and addresses the node claims (machines, subnets).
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

        // 4. LAN and loopback stay local.
        rules.put(
            JSONObject()
                .put("ip_is_private", true)
                .put("action", "route")
                .put("outbound", TAG_DIRECT),
        )

        // 5. User exclusions.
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

        return JSONObject()
            .put("rules", rules)
            .put("final", if (o.exitEnabled) TAG_EXIT else TAG_DIRECT)
            .put("auto_detect_interface", true)
            .put("default_domain_resolver", "local")
    }
}
