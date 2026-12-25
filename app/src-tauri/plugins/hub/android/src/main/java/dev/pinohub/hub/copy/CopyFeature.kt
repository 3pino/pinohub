package dev.pinohub.hub.copy

import android.app.AppOpsManager
import android.app.NotificationManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.provider.Settings
import dev.pinohub.hub.AppLog
import dev.threepino.shizuku.SettingChecks
import dev.threepino.shizuku.ShizukuShell
import rikka.shizuku.Shizuku

/** The Android setting "Pinohub Clip 送信". The watcher and Shizuku's binder both live in the core process. */
object CopyFeature {
    data class Status(val on: Boolean, val hasShizuku: Boolean)

    fun hasOverlay(ctx: Context): Boolean = Settings.canDrawOverlays(ctx)

    fun shizukuReady(ctx: Context): Boolean = ShizukuShell.state(ctx) == ShizukuShell.State.READY

    fun status(ctx: Context): Status = Status(CopySettings(ctx).wanted, shizukuReady(ctx))

    /** Called once at core startup. Start and stop in response to Shizuku, not to the WebView lifecycle. */
    fun init(ctx: Context) {
        val app = ctx.applicationContext
        runCatching {
            val nm = app.getSystemService(NotificationManager::class.java)
            // Remove notices left by prior versions. Received clip notifications use other tags.
            nm.cancel("pinohub-copy-status", 4001)
            nm.deleteNotificationChannel("pinohub-copy")
        }
        Shizuku.addBinderDeadListener { CopyWatch.refresh(app, binderDied = true) }
        Shizuku.addRequestPermissionResultListener { _, _ -> CopyWatch.refresh(app) }
        Shizuku.addBinderReceivedListenerSticky { CopyWatch.refresh(app) }
        // Nothing reports a permission given in the Shizuku app, or a watch that ended by itself: look again
        // whenever the screen turns on. No timer (development/push.md)
        app.registerReceiver(
            object : BroadcastReceiver() {
                override fun onReceive(context: Context, intent: Intent) = CopyWatch.refresh(app)
            },
            IntentFilter(Intent.ACTION_SCREEN_ON),
        )
        // The overlay permission given or taken in Android's settings: at once
        app.getSystemService(AppOpsManager::class.java)
            .startWatchingMode(AppOpsManager.OPSTR_SYSTEM_ALERT_WINDOW, app.packageName) { _, _ -> CopyWatch.refresh(app) }
    }

    /** Turns it on or off. Null when done, otherwise the words for the screen. */
    fun set(ctx: Context, on: Boolean): String? {
        if (on) {
            val ready = ShizukuShell.awaitPermission(ctx) == ShizukuShell.State.READY
            if (!hasOverlay(ctx)) {
                if (!ready) return "Shizuku が必要です"
                val result = SettingChecks.fix(ctx, listOf(CopyRules.OVERLAY_ITEM))
                if (!result.items.all { it.ok }) {
                    result.items.filter { !it.ok }.forEach { AppLog.w("CopyFeature", "${it.id}: ${it.error}") }
                    return "「他のアプリの上に重ねて表示」を許可できませんでした"
                }
            }
        }
        CopySettings(ctx).wanted = on
        CopyWatch.refresh(ctx)
        return null
    }
}
