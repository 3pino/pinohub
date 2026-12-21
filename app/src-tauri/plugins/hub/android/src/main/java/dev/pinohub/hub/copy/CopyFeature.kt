package dev.pinohub.hub.copy

import android.content.Context
import dev.pinohub.hub.AppLog
import dev.threepino.shizuku.SettingChecks
import dev.threepino.shizuku.ShizukuShell

/**
 * The setting 「コピー時に送信ボタンを表示」: turning it on needs Shizuku (the watch reads the log through it) and the
 * permission to draw over other apps (given through Shizuku). Runs in the core's process (Shizuku's binder is there).
 * Blocks.
 */
object CopyFeature {
    private const val TAG = "CopyFeature"
    private val NEEDED = listOf("overlay")

    fun isOn(ctx: Context): Boolean = CopySettings(ctx).wanted && SettingChecks.check(ctx, NEEDED).all { it.ok }

    /** The core's process started: the watch goes on when the button is on. */
    fun resume(ctx: Context) {
        if (CopySettings(ctx).wanted) CopyWatch.start(ctx)
    }

    /** Turns it on or off. Null when done, otherwise the words for the screen. */
    fun set(ctx: Context, on: Boolean): String? {
        val s = CopySettings(ctx)
        if (!on) {
            s.wanted = false
            CopyWatch.stop(ctx)
            return null
        }
        if (ShizukuShell.awaitPermission(ctx) != ShizukuShell.State.READY) return "Shizuku が必要です"
        val r = SettingChecks.fix(ctx, NEEDED)
        if (!r.items.all { it.ok }) {
            r.items.filter { !it.ok }.forEach { AppLog.w(TAG, "${it.id}: ${it.error}") }
            return "「他のアプリの上に重ねて表示」を許可できませんでした"
        }
        s.wanted = true
        CopyWatch.start(ctx)
        return null
    }
}
