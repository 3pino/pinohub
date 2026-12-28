package dev.pinohub.hub.copy

import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.copy.CopyWatchGate.Action
import dev.threepino.shizuku.ShizukuShell
import rikka.shizuku.Shizuku
import java.io.InputStream

/**
 * Watches ClipboardService denials through Shizuku's logcat process (development/push.md).
 * The clipboard listener makes Android emit a denial while Pinohub is in the background; the line
 * triggers [CopyReader], which briefly focuses an invisible overlay to read and send the clipboard.
 * While Pinohub is in front there is no denial: the listener itself is called, and triggers the same read.
 * [refresh] starts or stops the watch as the conditions say; [CopyFeature] calls it when they may have changed.
 */
object CopyWatch {
    private const val TAG = "CopyWatch"
    private val main = Handler(Looper.getMainLooper())
    private val gate = CopyWatchGate()
    private var listener: ClipboardManager.OnPrimaryClipChangedListener? = null
    private var process: java.lang.Process? = null
    private var input: InputStream? = null
    @Volatile private var ownAtMs: Long? = null
    private var pendingRead: Runnable? = null

    /** Pinohub puts text on the clipboard (e.g. from another device): ignore briefly and never echo it back. */
    fun ownText(text: String) {
        ownAtMs = SystemClock.elapsedRealtime()
        cancelPendingRead()
        CopyReader.markOwn(CopyRules.clipSignature(text, null))
    }

    /** Pinohub puts a file/image URI on the clipboard: ignore briefly and never echo it back. */
    fun ownUri(uri: String) {
        ownAtMs = SystemClock.elapsedRealtime()
        cancelPendingRead()
        CopyReader.markOwn(CopyRules.uriSignature(uri))
    }

    @Synchronized
    fun refresh(ctx: Context, binderDied: Boolean = false) {
        val app = ctx.applicationContext
        val wanted = CopySettings(app).wanted
        // While it is off, there is nothing to ask the system or Shizuku (this runs on every screen on)
        val action = gate.update(
            wanted,
            wanted && CopyFeature.hasOverlay(app),
            wanted && !binderDied && CopyFeature.shizukuReady(app),
            SystemClock.elapsedRealtime(),
        )
        when (action) {
            Action.START -> Thread({ read(app) }, "pinohub-copy-watch").apply {
                isDaemon = true
                start()
            }
            Action.STOP -> {
                AppLog.i(TAG, "stopping the watch (${describe(app)})", change = true)
                cleanUpCapture(app)
                runCatching { process?.destroy() }
                runCatching { input?.close() }
            }
            Action.NONE -> Unit
        }
        if (!wanted) CopyReader.reset()
    }

    /** One line for the log and the report: why copies are or are not being watched. */
    @Synchronized
    fun describe(ctx: Context): String =
        "auto-send: ${if (CopySettings(ctx).wanted) "on" else "off"}, " +
            "overlay permission: ${if (CopyFeature.hasOverlay(ctx)) "yes" else "no"}, " +
            "Shizuku: ${ShizukuShell.state(ctx).code}, watching: ${if (gate.accepting) "yes" else "no"}"

    private fun read(app: Context) {
        var child: java.lang.Process? = null
        try {
            val mark = CopyRules.logcatMark(android.os.Process.myUid())
            // A restart of Shizuku's server leaves its logcat running: the server's blocked SIGPIPE is inherited, so
            // the failing writes do not end it, and it goes on reading the whole log
            ShizukuShell.exec(listOf("pkill", "-f", "logcat .* $mark"), timeoutSeconds = 10)
            val args = CopyRules.logcatArgs(CopyRules.logcatSince(System.currentTimeMillis()), Build.VERSION.SDK_INT, mark)
            // Like ShizukuShell.exec, but keep stdout open instead of collecting a command's output.
            val start = Shizuku::class.java.getDeclaredMethod(
                "newProcess", Array<String>::class.java, Array<String>::class.java, String::class.java,
            ).apply { isAccessible = true }
            val stream = synchronized(this) {
                if (!gate.accepting) return
                val p = start.invoke(null, args, null, null) as java.lang.Process
                child = p
                process = p
                runCatching { p.outputStream.close() }
                p.inputStream.also {
                    input = it
                    // Called only while Pinohub is in front, where Android logs no denial
                    val added = ClipboardManager.OnPrimaryClipChangedListener { changed(app) }
                    listener = added
                    main.post {
                        runCatching { app.getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(added) }
                            .onFailure { t -> AppLog.w(TAG, "no clipboard listener: ${t.javaClass.simpleName}") }
                    }
                }
            }
            AppLog.i(TAG, "reading logcat through Shizuku", change = true)
            stream.bufferedReader().useLines { lines ->
                for (line in lines) {
                    if (CopyRules.isClipChange(line, app.packageName)) changed(app)
                }
            }
        } catch (t: Throwable) {
            synchronized(this) {
                if (gate.accepting) AppLog.w(TAG, "Shizuku logcat ended: ${t.javaClass.simpleName}", change = true)
            }
        } finally {
            runCatching { child?.destroy() }
            synchronized(this) {
                val byItself = gate.accepting
                process = null
                input = null
                cleanUpCapture(app)
                val startAgain = gate.closed(SystemClock.elapsedRealtime())
                if (byItself) {
                    val running = if (runCatching { Shizuku.pingBinder() }.getOrDefault(false)) "yes" else "no"
                    val wait = gate.waitMs / 1000
                    AppLog.w(TAG, "watch ended by itself (Shizuku running: $running), a screen on after $wait s starts it again", change = true)
                }
                if (startAgain) refresh(app)
            }
        }
    }

    private fun cleanUpCapture(app: Context) {
        cancelPendingRead()
        CopyReader.cancel()
        val added = listener ?: return
        listener = null
        main.post {
            runCatching { app.getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(added) }
        }
    }

    @Synchronized
    private fun cancelPendingRead() {
        pendingRead?.let { main.removeCallbacks(it) }
        pendingRead = null
    }

    @Synchronized
    private fun changed(ctx: Context) {
        if (!gate.accepting) return
        val now = SystemClock.elapsedRealtime()
        val own = ownAtMs
        if (own != null && CopyRules.isWithinOwnCopy(now, own)) {
            // A few ms: Pinohub's own write. Longer: possibly the user's copy, dropped by the same rule.
            AppLog.i(TAG, "not sent: ${now - own} ms after Pinohub's own copy", change = true)
            return
        }
        // The user copied something: a clip from another device which is still being read does not replace it
        dev.pinohub.hub.push.Clips.copies.next()
        cancelPendingRead()
        val capture = object : Runnable {
            override fun run() {
                synchronized(this@CopyWatch) {
                    if (pendingRead !== this) return
                    pendingRead = null
                    if (gate.accepting && !CopyRules.isWithinOwnCopy(SystemClock.elapsedRealtime(), ownAtMs)) {
                        CopyReader.captureAndSend(ctx)
                    }
                }
            }
        }
        pendingRead = capture
        main.postDelayed(capture, CopyRules.READ_DEBOUNCE_MS)
    }
}
