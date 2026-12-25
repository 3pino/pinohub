package dev.pinohub.hub.tunnel

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions

/**
 * Drives AdGuard and AdGuard VPN through their documented "Automation" broadcast receivers.
 * Each app has Automation switched on in its own settings and shows a password there; the password
 * goes in as the `password` extra of every intent. No Shizuku/root needed.
 */
object Automation {
    private const val ADGUARD_RECEIVER = "com.adguard.android.receiver.AutomationReceiver"
    private const val VPN_RECEIVER = "com.adguard.vpn.receivers.AutomationReceiver"

    /** @return false if the password for this app has not been entered yet. */
    fun adguard(ctx: Context, s: TunnelSettings, action: String, vararg extra: Pair<String, String>): Boolean =
        send(ctx, Companions.ADGUARD, ADGUARD_RECEIVER, s.adguardPassword, action, extra)

    fun adguardVpn(ctx: Context, s: TunnelSettings, action: String, vararg extra: Pair<String, String>): Boolean =
        send(ctx, Companions.ADGUARD_VPN, VPN_RECEIVER, s.adguardVpnPassword, action, extra)

    /** Point AdGuard's outbound proxy at pinohub, switch it on and make sure protection is running. */
    fun adguardUsePinohub(ctx: Context, s: TunnelSettings, quiet: Boolean): Boolean {
        val q = if (quiet) arrayOf("quiet" to "true") else emptyArray()
        val server = "type=SOCKS5&host=127.0.0.1&port=${s.options.proxyPort}&udp=true"
        if (!adguard(ctx, s, "proxy_default", "server" to server, *q)) return false
        adguard(ctx, s, "proxy_state", "enable" to "true", *q)
        adguard(ctx, s, "start", *q)
        return true
    }

    private fun send(
        ctx: Context,
        pkg: String,
        cls: String,
        password: String,
        action: String,
        extra: Array<out Pair<String, String>>,
    ): Boolean {
        if (password.isEmpty()) return false
        val i = Intent(action).setComponent(ComponentName(pkg, cls)).putExtra("password", password)
        for ((k, v) in extra) i.putExtra(k, v)
        return runCatching { ctx.sendBroadcast(i); true }.getOrElse {
            // Not its message: the intent carries the app's password
            AppLog.w("Automation", "$pkg $action failed: ${it.javaClass.simpleName}")
            false
        }
    }
}
