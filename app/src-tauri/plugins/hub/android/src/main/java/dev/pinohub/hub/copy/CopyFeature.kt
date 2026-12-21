package dev.pinohub.hub.copy

import android.content.Context
import android.os.Build
import android.provider.Settings
import dev.pinohub.hub.AppLog
import dev.threepino.shizuku.SettingChecks
import dev.threepino.shizuku.ShizukuShell

/**
 * The setting 「コピー時に送信ボタンを表示」: turning it on puts the accessibility service ([CopyService]) in place
 * through Shizuku, with what its pause needs ([CopyPause]: writing the secure settings, the usage access).
 * Runs in the core's process (Shizuku's binder is there). Blocks.
 */
object CopyFeature {
    private const val TAG = "CopyFeature"

    private val SERVICE_ID = "accessibility:${CopyService::class.java.name}"
    private val NEEDED = listOf(SERVICE_ID, "secure_settings", "usage_access")

    /** On: the user wants it, and the service is on or only paused. */
    fun isOn(ctx: Context): Boolean =
        CopySettings(ctx).wanted && (CopyPause.active(ctx) != null || SettingChecks.check(ctx, listOf(SERVICE_ID)).all { it.ok })

    /** Turns it on or off. Null when done, otherwise the words for the screen. */
    fun set(ctx: Context, on: Boolean): String? {
        if (on == isOn(ctx)) return null
        val s = CopySettings(ctx)
        if (!on) {
            s.wanted = false
            CopyPause.forget(ctx)
            return if (removeService(ctx)) null else "Accessibility を無効にできませんでした"
        }
        val r = SettingChecks.fix(ctx, NEEDED)
        if (r.items.all { it.ok }) {
            s.wanted = true
            PauseApps.markStale(ctx)
            return null
        }
        r.items.filter { !it.ok }.forEach { AppLog.w(TAG, "${it.id}: ${it.error}") }
        // Without the pause, an app of Offsave's list would not run: the service does not stay on alone
        if (r.items.any { it.id == SERVICE_ID && it.ok }) removeService(ctx)
        return if (r.shizuku != ShizukuShell.State.READY) "Shizuku が必要です" else "Accessibility を有効にできませんでした"
    }

    /** Takes the service out of the system's list (by itself, or through Shizuku without WRITE_SECURE_SETTINGS). */
    private fun removeService(ctx: Context): Boolean {
        if (!CopyPause.serviceListed(ctx)) return true
        val cls = CopyService::class.java.name
        if (CopyPause.canWriteSecure(ctx) && CopyPause.write(ctx) { ServiceList.without(it, ctx.packageName, cls) }) {
            return !CopyPause.serviceListed(ctx)
        }
        if (ShizukuShell.state(ctx) != ShizukuShell.State.READY) return false
        val current = runCatching { Settings.Secure.getString(ctx.contentResolver, "enabled_accessibility_services") }.getOrNull()
        val next = ServiceList.without(current, ctx.packageName, cls)
        val args = if (next == null) {
            listOf("settings", "delete", "secure", "enabled_accessibility_services")
        } else {
            listOf("settings", "put", "secure", "enabled_accessibility_services", next)
        }
        val result = ShizukuShell.exec(args, timeoutSeconds = 15)
        if (!result.ok) AppLog.w(TAG, "${args.joinToString(" ")}: ${result.exitCode} ${result.output} (sdk ${Build.VERSION.SDK_INT})")
        return !CopyPause.serviceListed(ctx)
    }
}
