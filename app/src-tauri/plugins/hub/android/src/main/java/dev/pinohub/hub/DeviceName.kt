package dev.pinohub.hub

import android.content.Context
import android.os.Build
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.tunnel.TunnelSettings

/**
 * This device's name: its name on the tailnet (the MagicDNS short name, `pixel`), the one name of a device in Pinohub
 * and the 3pino Works apps (development/tunnel.md, "デバイスの名前"). The core says it; what it said last is kept for
 * when the tailnet is not up. A name is only shown, and matched by the conditions of an exclude list: a device is told
 * from another by its ID. In the core's process only: the sync's process asks it (SyncCore.env).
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

    /** The name on the tailnet; null: this device has not been on one yet. */
    fun tailnet(ctx: Context): String? = TunnelSettings(ctx).tailnetName.ifEmpty { null }

    /** What is shown and sent: the name on the tailnet, or the device's model while there is none. */
    fun shown(ctx: Context): String = tailnet(ctx) ?: Build.MODEL ?: "Android"

    /** The core said this device's full name (every time the state is read: most often the same one). */
    fun seen(ctx: Context, dns: String) {
        val name = short(dns) ?: return
        val settings = TunnelSettings(ctx)
        if (settings.tailnetName == name) return
        settings.tailnetName = name
        PushClient.helloChanged()
    }
}
