package dev.pinohub.hub

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.pinohub.hub.installer.RunningApps
import dev.pinohub.hub.installer.SelfUpdate
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import kotlin.concurrent.thread

/**
 * Brings the service back after a reboot (if "start at boot" is on) and after an update of
 * pinohub itself (if it was running before: the update kills the process). After an update
 * started from pinohub's screen, opens the screen again.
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
        if (intent.action == Intent.ACTION_MY_PACKAGE_REPLACED &&
            SelfUpdate.takeReopen(context.filesDir, Hub.versionName())
        ) {
            val app = context.applicationContext
            val done = goAsync()
            thread(name = "pinohub-reopen") {
                try {
                    RunningApps.openOwnScreen(app)
                } catch (t: Throwable) {
                    AppLog.w("BootReceiver", "could not open the screen again: ${t.message}")
                } finally {
                    done.finish()
                }
            }
        }
    }
}
