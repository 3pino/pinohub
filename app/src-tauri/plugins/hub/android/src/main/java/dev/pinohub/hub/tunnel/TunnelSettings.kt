package dev.pinohub.hub.tunnel

import android.content.Context
import android.content.SharedPreferences
import dev.pinohub.hub.Companions

/**
 * Stored settings of the tunnel, plus the hub's own switches. Read and written here in SharedPreferences; the settings'
 * master copy is in the unified folder, which [dev.pinohub.hub.data.DataFolder] keeps the same.
 */
class TunnelSettings(private val context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** The auth key, and the user names and passwords: a file of their own, which the backup leaves out. */
    private val secrets: SharedPreferences =
        context.applicationContext.getSharedPreferences(SECRET_PREFS, Context.MODE_PRIVATE)

    var options: TunnelOptions
        get() = TunnelOptions(
            authKey = secret("auth_key"),
            hostname = str("hostname"),
            controlUrl = str("control_url"),
            useAdguard = prefs.getBoolean("use_adguard", true),
            proxyPort = prefs.getInt("proxy_port", 1081),
            exitEnabled = prefs.getBoolean("exit_enabled", true),
            exitHost = str("exit_host", "127.0.0.1"),
            exitPort = prefs.getInt("exit_port", 1080),
            exitUser = secret("exit_user"),
            exitPassword = secret("exit_password"),
            powerMode = str("power_mode", "auto"),
            excludedDomains = str("excluded_domains"),
        )
        set(o) {
            secrets.edit()
                .putString("auth_key", o.authKey.trim())
                .putString("exit_user", o.exitUser)
                .putString("exit_password", o.exitPassword)
                .apply()
            prefs.edit()
                .putString("hostname", o.hostname.trim())
                .putString("control_url", o.controlUrl.trim())
                .putBoolean("use_adguard", o.useAdguard)
                .putInt("proxy_port", o.proxyPort)
                .putBoolean("exit_enabled", o.exitEnabled)
                .putString("exit_host", o.exitHost.trim().ifEmpty { "127.0.0.1" })
                .putInt("exit_port", o.exitPort)
                .putString("power_mode", o.powerMode.takeIf { it in TunnelOptions.POWER_MODES } ?: "auto")
                .putString("excluded_domains", o.excludedDomains)
                .apply()
        }

    /** [options] with the companion apps that are not installed left out (what the core runs with). */
    val effectiveOptions: TunnelOptions
        get() = options.effective(
            Companions.installed(context, Companions.ADGUARD),
            Companions.installed(context, Companions.ADGUARD_VPN),
        )

    /** Password of AdGuard's Automation (Settings > Automation). Used by the fix buttons only. */
    var adguardPassword: String
        get() = secret("adguard_pw")
        set(v) = secrets.edit().putString("adguard_pw", v.trim()).apply()

    /** Password of AdGuard VPN's Automation (Settings > General > Advanced > Automation). */
    var adguardVpnPassword: String
        get() = secret("adguard_vpn_pw")
        set(v) = secrets.edit().putString("adguard_vpn_pw", v.trim()).apply()

    var startOnBoot: Boolean
        get() = prefs.getBoolean("start_on_boot", false)
        set(v) = prefs.edit().putBoolean("start_on_boot", v).apply()

    /** 「モバイル通信でも同期」: Pinohub Sync on metered networks too. */
    var syncMobile: Boolean
        get() = prefs.getBoolean("sync_mobile", false)
        set(v) = prefs.edit().putBoolean("sync_mobile", v).apply()

    /** The size and the rate of the extra screen's picture (the dialog's choices; [dev.pinohub.hub.display.DisplayChoices]). */
    var displayScale: Int
        get() = dev.pinohub.hub.display.DisplayChoices.scale(prefs.getInt("display_scale", 0))
        set(v) = prefs.edit().putInt("display_scale", dev.pinohub.hub.display.DisplayChoices.scale(v)).apply()

    /** The Hz the user chose; 0: none, and setting 0 leaves what was chosen. */
    var displayHz: Int
        get() = dev.pinohub.hub.display.DisplayChoices.hz(prefs.getInt("display_hz", 0), prefs.getInt("display_fps", 0))
        set(v) {
            if (v in dev.pinohub.hub.display.DisplayChoices.RATES) prefs.edit().putInt("display_hz", v).apply()
        }

    /** The way up the extra screen is held in (a [dev.pinohub.hub.display.DisplayOrientation] word). */
    var displayOrientation: String
        get() = dev.pinohub.hub.display.DisplayOrientation.clean(prefs.getString("display_orientation", null))
        set(v) = prefs.edit().putString("display_orientation", dev.pinohub.hub.display.DisplayOrientation.clean(v)).apply()

    /** The user started the service and has not stopped it (brought back after boot/update). */
    var wantRunning: Boolean
        get() = prefs.getBoolean("want_running", false)
        set(v) = prefs.edit().putBoolean("want_running", v).apply()

    /**
     * The first-run setup (onboarding) was finished or left. Before it existed, a device that had
     * already joined the tailnet (Tailscale's state saved) counts as set up.
     */
    var onboarded: Boolean
        get() = if (prefs.contains("onboarded")) {
            prefs.getBoolean("onboarded", false)
        } else {
            TunnelPaths.of(context.filesDir).tailscaleState.listFiles()?.isNotEmpty() == true
        }
        set(v) = prefs.edit().putBoolean("onboarded", v).apply()

    /** 3pino Works Server (`http://host:8100`), where pinohub gets its messages and clips. Empty: none. */
    var serverUrl: String
        get() = str("server_url")
        set(v) = prefs.edit().putString("server_url", v.trim()).apply()

    /** This install's id on the server (made once, random). */
    val deviceId: String
        @Synchronized get() = str("device_id").ifEmpty {
            dev.pinohub.hub.push.PushProtocol.newDeviceId().also { prefs.edit().putString("device_id", it).apply() }
        }

    /** This device's name on the tailnet, as the core last said it (DeviceName.kt). Empty: not yet. */
    var tailnetName: String
        get() = str("tailnet_name")
        set(v) = prefs.edit().putString("tailnet_name", v).apply()

    /** The last message from the server passed on (a message seen again after a reconnect is skipped). */
    var lastSeq: Long
        get() = prefs.getLong("push_last_seq", 0)
        set(v) = prefs.edit().putLong("push_last_seq", v).apply()

    /** The apps screen offers pre-releases (beta versions) of the 3pino Works apps too. */
    var beta: Boolean
        get() = prefs.getBoolean("beta", false)
        set(v) = prefs.edit().putBoolean("beta", v).apply()

    private fun str(key: String, def: String = ""): String = prefs.getString(key, def) ?: def

    private fun secret(key: String): String = secrets.getString(key, "") ?: ""

    companion object {
        const val PREFS = "pinohub-tunnel"

        /** Named in res/xml's backup rules. */
        const val SECRET_PREFS = "pinohub-secrets"
    }
}
