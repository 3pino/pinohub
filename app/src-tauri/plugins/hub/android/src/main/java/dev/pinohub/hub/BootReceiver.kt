package dev.pinohub.hub

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings

/**
 * Brings the service back after a reboot (if "start at boot" is on) and after an update of
 * pinohub itself (if it was running before: the update kills the process).
 */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Hub.init(context)
        val settings = TunnelSettings(context)
        val start = when (intent.action) {
            Intent.ACTION_BOOT_COMPLETED -> settings.startOnBoot && settings.wantRunning
            Intent.ACTION_MY_PACKAGE_REPLACED -> settings.wantRunning
            else -> false
        }
        if (start) {
            AppLog.i("BootReceiver", "starting the service after ${intent.action}")
            TunnelService.start(context)
        }
    }
}
