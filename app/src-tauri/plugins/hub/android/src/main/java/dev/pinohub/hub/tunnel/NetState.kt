package dev.pinohub.hub.tunnel

import android.app.usage.UsageStatsManager
import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import dev.pinohub.hub.Hub
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

/**
 * What the device says about its connection, for the report: settings that can stop traffic by
 * themselves (airplane mode, a global proxy, data saver, private DNS, a wrong clock), and every
 * network with its transport, capabilities, DNS servers and routes.
 */
object NetState {
    private val TRANSPORTS = listOf(
        NetworkCapabilities.TRANSPORT_WIFI to "WIFI",
        NetworkCapabilities.TRANSPORT_CELLULAR to "CELLULAR",
        NetworkCapabilities.TRANSPORT_ETHERNET to "ETHERNET",
        NetworkCapabilities.TRANSPORT_BLUETOOTH to "BLUETOOTH",
        NetworkCapabilities.TRANSPORT_VPN to "VPN",
    )

    private val CAPABILITIES = listOf(
        NetworkCapabilities.NET_CAPABILITY_INTERNET to "INTERNET",
        NetworkCapabilities.NET_CAPABILITY_VALIDATED to "VALIDATED",
        NetworkCapabilities.NET_CAPABILITY_NOT_VPN to "NOT_VPN",
        NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL to "CAPTIVE_PORTAL",
        NetworkCapabilities.NET_CAPABILITY_NOT_METERED to "NOT_METERED",
        NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED to "NOT_RESTRICTED",
        NetworkCapabilities.NET_CAPABILITY_NOT_SUSPENDED to "NOT_SUSPENDED",
        NetworkCapabilities.NET_CAPABILITY_NOT_ROAMING to "NOT_ROAMING",
    )

    /** The name of an app standby bucket (`UsageStatsManager.STANDBY_BUCKET_*`). */
    fun bucketName(bucket: Int): String = when (bucket) {
        5 -> "exempted"
        10 -> "active"
        20 -> "working set"
        30 -> "frequent"
        40 -> "rare"
        45 -> "restricted"
        50 -> "never"
        else -> "unknown ($bucket)"
    }

    /** The name of `ConnectivityManager.RESTRICT_BACKGROUND_STATUS_*`. */
    fun dataSaverName(status: Int): String = when (status) {
        ConnectivityManager.RESTRICT_BACKGROUND_STATUS_DISABLED -> "off"
        ConnectivityManager.RESTRICT_BACKGROUND_STATUS_WHITELISTED -> "on, this app is allowed"
        ConnectivityManager.RESTRICT_BACKGROUND_STATUS_ENABLED -> "ON, background data of this app is restricted"
        else -> "unknown ($status)"
    }

    private fun transports(caps: NetworkCapabilities?): String =
        TRANSPORTS.filter { caps?.hasTransport(it.first) == true }.joinToString("+") { it.second }.ifEmpty { "?" }

    private fun global(ctx: Context, key: String): String? =
        runCatching { Settings.Global.getString(ctx.contentResolver, key) }.getOrNull()

    /** The settings and the networks, one line each. Every item is read on its own: one that fails shows "?". */
    fun describe(ctx: Context): String {
        val sb = StringBuilder()
        fun line(name: String, read: () -> Any?) {
            val v = runCatching { read() }.getOrElse { "? (${it.javaClass.simpleName})" }
            sb.append(name).append(": ").append(v ?: "none").append('\n')
        }
        val cm = Hub.connectivity
        val pm = ctx.getSystemService(PowerManager::class.java)

        line("airplane mode") { Settings.Global.getInt(ctx.contentResolver, Settings.Global.AIRPLANE_MODE_ON, 0) == 1 }
        line("global proxy") { cm.defaultProxy?.toString() }
        line("http_proxy setting") { global(ctx, "http_proxy")?.takeIf { it.isNotEmpty() && it != ":0" } }
        line("private DNS") {
            val mode = global(ctx, "private_dns_mode") ?: "default"
            if (mode == "hostname") "hostname ${global(ctx, "private_dns_specifier")}" else mode
        }
        line("data saver") { dataSaverName(cm.restrictBackgroundStatus) }
        line("battery saver") { pm?.isPowerSaveMode }
        line("doze (idle)") { pm?.isDeviceIdleMode }
        line("battery optimization ignored") { pm?.isIgnoringBatteryOptimizations(ctx.packageName) }
        line("standby bucket") {
            if (Build.VERSION.SDK_INT >= 28) ctx.getSystemService(UsageStatsManager::class.java)?.appStandbyBucket?.let { bucketName(it) } else null
        }
        line("default network active") { cm.isDefaultNetworkActive }
        line("clock") {
            val auto = Settings.Global.getInt(ctx.contentResolver, Settings.Global.AUTO_TIME, -1)
            "${SimpleDateFormat("yyyy-MM-dd HH:mm:ss Z", Locale.US).format(Date())} ${TimeZone.getDefault().id}, automatic time: " +
                when (auto) { 1 -> "on"; 0 -> "OFF"; else -> "?" }
        }

        sb.append("networks:\n")
        val active = cm.activeNetwork
        @Suppress("DEPRECATION")
        val all = cm.allNetworks
        if (all.isEmpty()) sb.append("  (none)\n")
        for (n in all) sb.append(network(cm, n, n == active))
        return sb.toString().trimEnd()
    }

    private fun network(cm: ConnectivityManager, n: Network, active: Boolean): String {
        val caps = cm.getNetworkCapabilities(n)
        val lp = cm.getLinkProperties(n)
        val sb = StringBuilder()
        sb.append("  net $n ${transports(caps)}${if (active) "  [default]" else ""}\n")
        val have = CAPABILITIES.filter { caps?.hasCapability(it.first) == true }.joinToString(" ") { it.second }
        val missing = CAPABILITIES.filter { caps != null && !caps.hasCapability(it.first) }
            .filter { it.second in listOf("INTERNET", "VALIDATED", "NOT_SUSPENDED") }.joinToString(" ") { "no-${it.second}" }
        sb.append("    capabilities: ${have.ifEmpty { "?" }}${if (missing.isNotEmpty()) "  ($missing)" else ""}\n")
        if (lp == null) return sb.toString()
        sb.append("    interface: ${lp.interfaceName ?: "?"}")
        if (Build.VERSION.SDK_INT >= 29 && lp.mtu > 0) sb.append(", mtu ${lp.mtu}")
        sb.append('\n')
        sb.append("    addresses: ${lp.linkAddresses.joinToString(" ") { it.address.hostAddress.orEmpty() }.take(160).ifEmpty { "none" }}\n")
        sb.append("    DNS: ${lp.dnsServers.joinToString(" ") { it.hostAddress.orEmpty() }.ifEmpty { "none" }}")
        if (Build.VERSION.SDK_INT >= 28 && lp.isPrivateDnsActive) sb.append("  (private DNS ${lp.privateDnsServerName ?: "automatic"})")
        sb.append('\n')
        val defaults = lp.routes.filter { it.isDefaultRoute }
        sb.append("    routes: ${lp.routes.size}, default: ")
        sb.append(defaults.joinToString("; ") { "${it.destination} via ${it.gateway?.hostAddress ?: "-"}" }.ifEmpty { "none" }).append('\n')
        lp.httpProxy?.let { sb.append("    proxy: $it\n") }
        return sb.toString()
    }

    /**
     * The paths to test: this app's own default network (Pinohub is outside its own VPN and AdGuard's, so it is not the
     * way other apps take), then every other non-VPN network that has internet by itself.
     */
    fun paths(): List<NetProbe.PathSpec> {
        val cm = Hub.connectivity
        val active = cm.activeNetwork
        val activeCaps = active?.let { cm.getNetworkCapabilities(it) }
        val out = mutableListOf(
            NetProbe.PathSpec(
                "default (Pinohub's own traffic): ${active?.let { "net $it ${transports(activeCaps)}" } ?: "no active network"}",
                null,
                activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true,
            ),
        )
        @Suppress("DEPRECATION")
        for (n in cm.allNetworks) {
            if (n == active) continue
            val caps = cm.getNetworkCapabilities(n) ?: continue
            if (!caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) continue
            // An app may not bind a socket to another app's VPN network (EPERM): it can only be tested as the default path
            if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) continue
            out += NetProbe.PathSpec("net $n ${transports(caps)} (by itself)", n, caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN))
        }
        return out
    }
}
