package dev.pinohub.hub

import android.content.Context
import android.os.Build
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.tunnel.TunnelSettings

/**
 * A name is only shown, and matched by the conditions of an exclude list: a device is told from another by its ID
 * (development/tunnel.md, "デバイスの名前"). For the core's process only: the sync's process asks it (SyncCore.env).
 */
object DeviceName {
    /**
     * The first label of a full name on the tailnet (`pixel.tail1234.ts.net.`), without the `pinohub-` Pinohub joins it
     * under; null: not a name.
     */
    fun short(dns: String): String? {
        val host = dns.trimEnd('.')
        val address = host.contains(':') || host.matches(Regex("[0-9.]+"))
        return if (address) null else host.substringBefore('.').removePrefix("pinohub-").ifEmpty { null }
    }

    /** Null: this device has not been on a tailnet yet. */
    fun tailnet(ctx: Context): String? = TunnelSettings(ctx).tailnetName.ifEmpty { null }

    fun shown(ctx: Context): String = tailnet(ctx) ?: Build.MODEL ?: "Android"

    fun seen(ctx: Context, dns: String) {
        val name = short(dns) ?: return
        val settings = TunnelSettings(ctx)
        if (settings.tailnetName == name) return
        settings.tailnetName = name
        PushClient.helloChanged()
    }
}
