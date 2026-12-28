package dev.pinohub.hub.link

import android.app.BroadcastOptions
import android.content.Context
import android.content.Intent
import android.os.Build
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.DeviceName
import dev.pinohub.hub.installer.ApkCheck
import dev.pinohub.hub.installer.Catalog
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings

/**
 * What the 3pino Works apps ask pinohub: which server, as whom, whether it is connected, and how the tailnet is
 * (development/link.md). Read through [LinkProvider]; a change is announced with [announce].
 *
 * Every question and every message is tied to the catalog (installer/Catalog.kt): an app counts
 * only when it is installed and signed with the catalog's certificate.
 */
object Link {
    /** The version of this interface (the `v` in the answers and in the broadcasts). */
    const val VERSION = 1
    const val AUTHORITY = "dev.pinohub.app.link"
    const val ACTION_SERVER_CHANGED = "dev.pinohub.action.SERVER_CHANGED"
    const val OWN_PACKAGE = "dev.pinohub.app"

    /** The columns of `content://dev.pinohub.app.link/server` (one row). */
    val SERVER_COLUMNS = arrayOf(
        "v", "url", "login", "state", "error", "tailnet", "server_peer", "problem", "device_id", "device_name",
    )

    data class Server(
        val url: String,
        val login: String,
        val state: String,
        val error: String,
        /** [Reach.tailnet]; empty when not said. */
        val tailnet: String = "",
        /** [Reach.serverPeer]. */
        val serverPeer: String = "unknown",
        /** What is wrong with the route from this device (a PC's administrator rights): nothing on Android. */
        val problem: String = "",
        /** This device's Pinohub id, and the name it is shown by (DeviceName.kt). */
        val deviceId: String = "",
        val deviceName: String = "",
    ) {
        fun row(): Array<Any> =
            arrayOf(VERSION, url, login, state, error, tailnet, serverPeer, problem, deviceId, deviceName)
    }

    fun server(ctx: Context): Server {
        val settings = TunnelSettings(ctx)
        val url = settings.serverUrl
        val s = if (url.isEmpty()) {
            Server("", "", "off", "")
        } else {
            Server(url, PushClient.login, PushClient.state.name.lowercase(), PushClient.error)
        }
        return s.copy(deviceId = settings.deviceId, deviceName = DeviceName.shown(ctx))
    }

    /** [server] with the tailnet, for an app's question (it asks the running core). */
    fun answer(ctx: Context): Server {
        val s = server(ctx)
        val core = TunnelService.state
        val ts = if (core == CoreState.Running) Reach.ask() else null
        val tailnet = Reach.tailnet(core, ts?.state)
        val peer = if (tailnet == "running" && ts != null) {
            Reach.serverPeer(s.url, ts.selfIps + ts.selfDns, ts.peers)
        } else {
            "unknown"
        }
        return s.copy(tailnet = tailnet, serverPeer = peer)
    }

    /** The catalog entry of an installed app signed with the catalog's certificate; null for anything else. */
    fun trusted(ctx: Context, pkg: String?): Catalog.Entry? {
        if (pkg == null) return null
        val entry = Catalog.ENTRIES.find { it.pkg == pkg } ?: return null
        return entry.takeIf { ApkCheck.installedCerts(ctx, pkg).contains(it.certSha256) }
    }

    /**
     * Sends a broadcast to an app. On Android 14 and later the receiver can ask who sent it
     * (`sentFromPackage`; tauri-kit's `PushReceiver` does), and gets the answer only when the sender
     * allows it here. Without this every message is ignored.
     */
    fun send(ctx: Context, intent: Intent) {
        if (Build.VERSION.SDK_INT >= 34) {
            val options = BroadcastOptions.makeBasic().setShareIdentityEnabled(true)
            ctx.sendBroadcast(intent, null, options.toBundle())
        } else {
            ctx.sendBroadcast(intent)
        }
    }

    @Volatile
    private var announced: Triple<String, String, String>? = null

    /**
     * Tells the installed apps the server (and who we are on it) when it, or this device's name, differs from the
     * last time told. The apps ask for the rest.
     */
    fun announce(ctx: Context) {
        val s = server(ctx)
        val now = Triple(s.url, s.login, s.deviceName)
        if (announced == now) return
        announced = now
        for (entry in Catalog.ENTRIES) {
            if (entry.pkg == OWN_PACKAGE) continue
            if (trusted(ctx, entry.pkg) == null) continue
            val intent = Intent(ACTION_SERVER_CHANGED)
                .setPackage(entry.pkg)
                .addFlags(Intent.FLAG_INCLUDE_STOPPED_PACKAGES or Intent.FLAG_RECEIVER_FOREGROUND)
                .putExtra("v", VERSION)
                .putExtra("url", s.url)
                .putExtra("login", s.login)
            runCatching { send(ctx, intent) }.onFailure { AppLog.w("Link", "announce to ${entry.pkg}: ${it.javaClass.simpleName}") }
        }
    }
}
