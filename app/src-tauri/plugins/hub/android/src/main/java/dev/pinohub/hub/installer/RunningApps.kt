package dev.pinohub.hub.installer

import android.app.ActivityManager
import android.content.Context
import dev.pinohub.hub.AppLog
import dev.threepino.shizuku.ShizukuShell
import dev.threepino.updaterestart.UpdateRestartClient
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import rikka.shizuku.Shizuku

/**
 * The apps as they run: asking about their work (tauri-kit's `tauri-plugin-update-restart`) and opening them again after
 * an update. All calls block.
 */
object RunningApps {
    private const val TAG = "RunningApps"
    private const val BINDER_WAIT_S = 8L

    /** False only when Shizuku says so: an app taken for stopped would be replaced without being asked. */
    fun running(pkg: String): Boolean = ShizukuShell.exec(listOf("pidof", pkg), timeoutSeconds = 5).exitCode != 1

    fun status(ctx: Context, pkg: String): UpdateRestartClient.Answer =
        UpdateRestartClient.status(ctx, pkg) { running(pkg) }

    fun prepare(ctx: Context, pkg: String, confirmed: String?): UpdateRestartClient.Answer =
        UpdateRestartClient.prepare(ctx, pkg, confirmed) { running(pkg) }

    /** Whether [pkg] says its window is on screen; false when it cannot be told. */
    fun windowVisible(ctx: Context, pkg: String): Boolean =
        (status(ctx, pkg) as? UpdateRestartClient.Answer.Running)?.status?.windowVisible == true

    /** Opens [pkg] as its icon does, with the shell's rights: Android keeps apps in the background from doing it. */
    fun open(ctx: Context, pkg: String) {
        val component = ctx.packageManager.getLaunchIntentForPackage(pkg)?.component?.flattenToString()
        if (component == null) {
            AppLog.w(TAG, "nothing opens $pkg")
            return
        }
        val r = ShizukuShell.exec(
            listOf(
                "am", "start", "--user", "current", "-a", "android.intent.action.MAIN",
                "-c", "android.intent.category.LAUNCHER", "-n", component,
            ),
            timeoutSeconds = 15,
        )
        if (!r.ok || r.output.contains("Error")) AppLog.w(TAG, "could not open $pkg: ${r.output.take(300)}")
    }

    /** Opens pinohub after its update. Shizuku's binder comes to a new process a moment after it starts. */
    fun openOwnScreen(ctx: Context) {
        val arrived = CountDownLatch(1)
        val listener = Shizuku.OnBinderReceivedListener { arrived.countDown() }
        Shizuku.addBinderReceivedListenerSticky(listener)
        val came = arrived.await(BINDER_WAIT_S, TimeUnit.SECONDS)
        Shizuku.removeBinderReceivedListener(listener)
        if (came) open(ctx, ctx.packageName) else AppLog.w(TAG, "Shizuku did not come: pinohub is not opened again")
    }

    /** Whether pinohub's screen (the `:ui` process) is what the user sees. */
    fun screenVisible(ctx: Context): Boolean =
        ctx.getSystemService(ActivityManager::class.java)?.runningAppProcesses.orEmpty().any {
            it.processName == "${ctx.packageName}:ui" &&
                it.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE
        }
}
