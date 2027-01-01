package dev.pinohub.hub.data

import android.content.Context
import android.net.VpnService
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.copy.CopySettings
import dev.pinohub.hub.copy.CopyWatch
import dev.pinohub.hub.core.Core
import dev.pinohub.hub.link.Link
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.push.PushProtocol
import dev.pinohub.hub.tunnel.Checks
import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.sharedsettings.SharedSettings
import dev.threepino.sharedsettings.Status
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Only the core's process uses this (development/data.md, "Android"). What is taken from the copy is applied as a save
 * on the screen is. Without all-files access nothing happens.
 */
object SharedCopy {
    private const val TAG = "SharedCopy"

    private val taken = AtomicBoolean()

    @Volatile
    private var unreadable = false

    /** Never throws: the caller's own work goes on without the copy. */
    @Synchronized
    fun sync(context: Context) {
        // The class only: a message can quote a value
        runCatching { run(context.applicationContext) }
            .onFailure { AppLog.w(TAG, "cannot keep the settings copy (${it.javaClass.simpleName})", change = true) }
    }

    private fun run(app: Context) {
        val settings = TunnelSettings(app)
        val options = settings.options
        val server = settings.serverUrl
        val copyWanted = CopySettings(app).wanted
        val report = DataFolder.syncWith(app) { SharedSettings.sync("pinohub", it, DataFolder.sharedSpec) } ?: return
        // The class of the failure only: a message can quote a value
        if (report.status == Status.FAILED) {
            AppLog.w(TAG, "cannot keep the settings copy (${report.error?.substringBefore(':')})", change = true)
        }
        unreadable = report.unreadable
        if (report.imported.isEmpty()) return
        taken.set(true)
        AppLog.i(TAG, "taken from the settings copy: ${report.imported.joinToString()}", change = true)

        val normalized = PushProtocol.normalizeServer(settings.serverUrl)
        if (normalized != null && normalized != settings.serverUrl) settings.serverUrl = normalized
        val serverChanged = settings.serverUrl != server
        if (serverChanged) {
            // Another server numbers its messages anew
            settings.lastSeq = 0
            PushClient.stop()
            Link.announce(app)
        }
        Checks.forgetExit()
        val state = TunnelService.state
        if (state != CoreState.Stopped && settings.options != options) {
            restart(app, settings)
        } else if (serverChanged && state == CoreState.Running) {
            PushClient.start(app, settings.options.proxyPort)
        }
        if (CopySettings(app).wanted != copyWanted) CopyWatch.refresh(app)
    }

    private fun restart(app: Context, settings: TunnelSettings) {
        val allowVpn = TunnelService.runningAllowVpn
        // Android's consent for a VPN can only be asked from the screen: the next start from there asks
        if (allowVpn && settings.effectiveOptions.ownVpn && VpnService.prepare(app) != null) {
            AppLog.w(TAG, "not restarted: the VPN is not allowed yet", change = true)
            return
        }
        runCatching { Core.restartService(app, allowVpn) }
            .onFailure { AppLog.w(TAG, "not restarted (${it.javaClass.simpleName})", change = true) }
    }

    /** `{ changed, unreadable }`. `changed`: values were taken since the screen last asked. */
    fun forScreen(context: Context): JSONObject {
        sync(context)
        return JSONObject().put("changed", taken.getAndSet(false)).put("unreadable", unreadable)
    }
}
