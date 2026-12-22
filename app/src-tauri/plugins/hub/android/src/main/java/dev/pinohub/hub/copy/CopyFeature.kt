package dev.pinohub.hub.copy

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.SystemClock
import android.provider.Settings
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.copy.CopyRules.WatchState
import dev.threepino.shizuku.SettingChecks
import dev.threepino.shizuku.ShizukuShell

/**
 * The Android setting "Pinohub Clip 送信" (clipboard auto-send): grants `SYSTEM_ALERT_WINDOW` and `READ_LOGS` once
 * through Shizuku (only when missing). After that, copy detection and auto-send run directly without Shizuku. Runs in
 * the core's process (Shizuku's binder is there). Blocks.
 */
object CopyFeature {
    private const val TAG = "CopyFeature"

    data class Status(
        val on: Boolean,
        val state: WatchState,
        val hasReadLogs: Boolean,
        val hasOverlay: Boolean,
        val cooldownMs: Long,
    )

    fun hasReadLogs(ctx: Context): Boolean =
        ctx.checkSelfPermission(Manifest.permission.READ_LOGS) == PackageManager.PERMISSION_GRANTED

    fun hasOverlay(ctx: Context): Boolean = Settings.canDrawOverlays(ctx)

    fun status(ctx: Context): Status {
        val wanted = CopySettings(ctx).wanted
        val readLogs = hasReadLogs(ctx)
        val overlay = hasOverlay(ctx)
        val state = when {
            !wanted -> WatchState.OFF
            !readLogs || !overlay -> WatchState.NO_PERMISSION
            CopyWatch.state == WatchState.OFF || CopyWatch.state == WatchState.NO_PERMISSION -> WatchState.NEEDS_OPEN
            else -> CopyWatch.state
        }
        val cooldown = CopyRules.denyCooldownRemainingMs(
            state,
            Build.VERSION.SDK_INT,
            SystemClock.elapsedRealtime(),
            CopyWatch.deniedAtMs,
            CopyWatch.retryPending,
        )
        return Status(
            on = wanted && readLogs && overlay,
            state = state,
            hasReadLogs = readLogs,
            hasOverlay = overlay,
            cooldownMs = cooldown,
        )
    }

    /** The core's process started: on Android 12- starts now; on Android 13+ waits for the app to open. */
    fun resume(ctx: Context) {
        val wanted = CopySettings(ctx).wanted
        CopyWatch.onResumeProcess(ctx, wanted, hasOverlay(ctx), hasReadLogs(ctx))
    }

    /** Called when the app is open in the foreground or the user presses resume; starts or waits for cooldown. */
    fun startFromForeground(ctx: Context, manual: Boolean = false): Status {
        val wanted = CopySettings(ctx).wanted
        CopyWatch.startFromForeground(ctx, wanted, hasOverlay(ctx), hasReadLogs(ctx), manual = manual)
        return status(ctx)
    }

    /** Called when the app leaves the foreground while waiting for the denial cooldown. */
    fun pauseFromBackground(ctx: Context): Status {
        CopyWatch.pauseRetry(ctx)
        return status(ctx)
    }

    /** Turns it on or off. Null when done, otherwise the words for the screen. */
    fun set(ctx: Context, on: Boolean): String? {
        val s = CopySettings(ctx)
        if (!on) {
            s.setWantedSync(false)
            CopyWatch.stop(ctx, WatchState.OFF)
            return null
        }
        val overlayOk = hasOverlay(ctx)
        val readLogsOk = hasReadLogs(ctx)
        val missing = CopyRules.missingPermissions(overlayOk, readLogsOk)
        if (missing.isNotEmpty()) {
            if (ShizukuShell.awaitPermission(ctx) != ShizukuShell.State.READY) return "Shizuku が必要です"
            if (!overlayOk) {
                val r = SettingChecks.fix(ctx, listOf(CopyRules.OVERLAY_ITEM))
                if (!r.items.all { it.ok }) {
                    r.items.filter { !it.ok }.forEach { AppLog.w(TAG, "${it.id}: ${it.error}") }
                    return "「他のアプリの上に重ねて表示」を許可できませんでした"
                }
            }
            if (!readLogsOk) {
                // Persist wanted and post the reopen notice before `pm grant READ_LOGS`, because AOSP grants the
                // `log` supplementary group and posts killUid() for the app UID immediately afterwards.
                s.setWantedSync(true)
                CopyWatch.notifyNeedsOpen(ctx)
                val r = SettingChecks.fix(ctx, listOf(CopyRules.READ_LOGS_ITEM))
                if (!r.items.all { it.ok }) {
                    r.items.filter { !it.ok }.forEach { AppLog.w(TAG, "${it.id}: ${it.error}") }
                    CopyWatch.cancelNotice(ctx)
                    s.setWantedSync(false)
                    return "ログの読み取り権限を許可できませんでした"
                }
                // Wait for the OS restart so the new process starts with the `log` supplementary group.
                return null
            }
        }
        s.setWantedSync(true)
        CopyWatch.startFromForeground(ctx, wanted = true, hasOverlay = true, hasReadLogs = true, manual = true)
        return null
    }
}
