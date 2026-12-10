package dev.pinohub.hub.tunnel

import android.content.Context
import android.content.SharedPreferences

/** Stored settings of the tunnel, plus the hub's own switches. Plain SharedPreferences. */
class TunnelSettings(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences("pinohub-tunnel", Context.MODE_PRIVATE)

    var options: TunnelOptions
        get() = TunnelOptions(
            authKey = str("auth_key"),
            hostname = str("hostname"),
            controlUrl = str("control_url"),
            proxyPort = prefs.getInt("proxy_port", 1081),
            exitEnabled = prefs.getBoolean("exit_enabled", true),
            exitHost = str("exit_host", "127.0.0.1"),
            exitPort = prefs.getInt("exit_port", 1080),
            exitUser = str("exit_user"),
            exitPassword = str("exit_password"),
            powerMode = str("power_mode", "auto"),
            excludedDomains = str("excluded_domains"),
        )
        set(o) {
            prefs.edit()
                .putString("auth_key", o.authKey.trim())
                .putString("hostname", o.hostname.trim())
                .putString("control_url", o.controlUrl.trim())
                .putInt("proxy_port", o.proxyPort)
                .putBoolean("exit_enabled", o.exitEnabled)
                .putString("exit_host", o.exitHost.trim().ifEmpty { "127.0.0.1" })
                .putInt("exit_port", o.exitPort)
                .putString("exit_user", o.exitUser)
                .putString("exit_password", o.exitPassword)
                .putString("power_mode", o.powerMode.takeIf { it in TunnelOptions.POWER_MODES } ?: "auto")
                .putString("excluded_domains", o.excludedDomains)
                .apply()
        }

    /** Password of AdGuard's Automation (Settings > Automation). Used by the fix buttons only. */
    var adguardPassword: String
        get() = str("adguard_pw")
        set(v) = prefs.edit().putString("adguard_pw", v.trim()).apply()

    /** Password of AdGuard VPN's Automation (Settings > General > Advanced > Automation). */
    var adguardVpnPassword: String
        get() = str("adguard_vpn_pw")
        set(v) = prefs.edit().putString("adguard_vpn_pw", v.trim()).apply()

    var startOnBoot: Boolean
        get() = prefs.getBoolean("start_on_boot", false)
        set(v) = prefs.edit().putBoolean("start_on_boot", v).apply()

    /** The user started the service and has not stopped it (brought back after boot/update). */
    var wantRunning: Boolean
        get() = prefs.getBoolean("want_running", false)
        set(v) = prefs.edit().putBoolean("want_running", v).apply()

    private fun str(key: String, def: String = ""): String = prefs.getString(key, def) ?: def
}
