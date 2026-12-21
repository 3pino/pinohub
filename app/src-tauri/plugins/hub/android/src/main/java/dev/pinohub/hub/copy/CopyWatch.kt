package dev.pinohub.hub.copy

import android.content.ClipboardManager
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.threepino.shizuku.ShizukuShell
import rikka.shizuku.Shizuku
import rikka.shizuku.ShizukuRemoteProcess

/**
 * Notices a copy in any app (development/push.md, "Android でコピーしたもの"). Android does not tell an app in the
 * background that the clipboard changed; it skips the app's listener and writes so to the system's log. So the core's
 * process keeps a listener, and reads the log (`logcat`, as the shell through Shizuku: the shell may read the log with
 * no question to the user) for that line ([CopyRules.isClipChange]). Then the button shows ([CopyButton]).
 *
 * Runs while the button is on. Without Shizuku (it stops on every reboot without root), it waits and tries again.
 */
object CopyWatch {
    private const val TAG = "CopyWatch"
    private const val RETRY_MS = 15_000L

    /** A change within this after Pinohub put something on the clipboard itself is its own. */
    private const val OWN_MS = 3_000L

    /** Two lines for one copy (Android writes one for each check) show the button once. */
    private const val SAME_COPY_MS = 1_000L

    private val main = Handler(Looper.getMainLooper())
    private val listener = ClipboardManager.OnPrimaryClipChangedListener {}

    @Volatile private var running = false
    @Volatile private var process: ShizukuRemoteProcess? = null
    @Volatile private var ownAt = 0L
    @Volatile private var shownAt = 0L
    private var thread: Thread? = null

    /** Pinohub puts something on the clipboard (a text from another device): not a copy to send. */
    fun ownCopy() {
        ownAt = SystemClock.elapsedRealtime()
    }

    @Synchronized
    fun start(ctx: Context) {
        if (running) return
        running = true
        val app = ctx.applicationContext
        // The listener must be there for Android to write the line (it is never called while Pinohub is behind)
        main.post { runCatching { app.getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(listener) } }
        thread = Thread({ loop(app) }, "pinohub-copy-watch").apply {
            isDaemon = true
            start()
        }
        AppLog.i(TAG, "started")
    }

    @Synchronized
    fun stop(ctx: Context) {
        if (!running) return
        running = false
        val app = ctx.applicationContext
        main.post { runCatching { app.getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(listener) } }
        runCatching { process?.destroy() }
        thread?.interrupt()
        thread = null
        CopyButton.hide()
        AppLog.i(TAG, "stopped")
    }

    private fun loop(ctx: Context) {
        var told = ""
        while (running) {
            val why = try {
                if (ShizukuShell.state(ctx) != ShizukuShell.State.READY) "Shizuku is not ready" else read(ctx)
            } catch (t: Throwable) {
                t.message ?: t.javaClass.simpleName
            }
            if (!running) break
            // The same reason once in the log, not every 15 seconds
            if (why != told) AppLog.w(TAG, "the log is not read: $why")
            told = why
            try {
                Thread.sleep(RETRY_MS)
            } catch (_: InterruptedException) {
                break
            }
        }
    }

    /** Reads the clipboard service's errors from now on, until logcat ends. Returns why it ended. */
    private fun read(ctx: Context): String {
        val args = arrayOf("logcat", "-v", "brief", "-T", CopyRules.logcatSince(System.currentTimeMillis()), "ClipboardService:E", "*:S")
        // newProcess is hidden (as in tauri-kit's ShizukuShell.exec): a long-running logcat needs its stream
        val m = Shizuku::class.java.getDeclaredMethod(
            "newProcess", Array<String>::class.java, Array<String>::class.java, String::class.java,
        )
        m.isAccessible = true
        val p = m.invoke(null, args, null, null) as ShizukuRemoteProcess
        process = p
        try {
            runCatching { p.outputStream.close() }
            p.inputStream.bufferedReader().useLines { lines ->
                for (line in lines) {
                    if (!running) break
                    if (CopyRules.isClipChange(line, ctx.packageName)) changed(ctx)
                }
            }
        } finally {
            runCatching { p.destroy() }
            process = null
        }
        return "logcat ended"
    }

    private fun changed(ctx: Context) {
        val now = SystemClock.elapsedRealtime()
        if (now - ownAt < OWN_MS || now - shownAt < SAME_COPY_MS) return
        shownAt = now
        CopyButton.show(ctx)
    }
}
