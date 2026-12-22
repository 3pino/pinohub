package dev.pinohub.hub.copy

import android.content.ClipboardManager
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.copy.CopyWatchGate.Action
import rikka.shizuku.Shizuku
import java.io.InputStream

/**
 * Watches ClipboardService denials through Shizuku's logcat process (development/push.md).
 * The clipboard listener makes Android emit a denial while Pinohub is in the background; the line
 * triggers [CopyReader], which briefly focuses an invisible overlay to read and send the clipboard.
 */
object CopyWatch {
    private const val TAG = "CopyWatch"
    private val main = Handler(Looper.getMainLooper())
    private val listener = ClipboardManager.OnPrimaryClipChangedListener {}
    private val gate = CopyWatchGate()
    private var listenerRegistered = false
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
        val action = gate.update(wanted, CopyFeature.hasOverlay(app), !binderDied && CopyFeature.shizukuReady(app))
        when (action) {
            Action.START -> Thread({ read(app) }, "pinohub-copy-watch").apply {
                isDaemon = true
                start()
            }
            Action.STOP -> {
                cleanUpCapture(app)
                runCatching { process?.destroy() }
                runCatching { input?.close() }
            }
            Action.NONE -> Unit
        }
        if (!wanted) CopyReader.reset()
    }

    private fun read(app: Context) {
        var child: java.lang.Process? = null
        try {
            val args = CopyRules.logcatArgs(CopyRules.logcatSince(System.currentTimeMillis()), Build.VERSION.SDK_INT)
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
                    listenerRegistered = true
                    main.post {
                        runCatching { app.getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(listener) }
                    }
                }
            }
            AppLog.i(TAG, "reading logcat through Shizuku")
            stream.bufferedReader().useLines { lines ->
                for (line in lines) {
                    if (CopyRules.isClipChange(line, app.packageName)) changed(app)
                }
            }
        } catch (t: Throwable) {
            synchronized(this) {
                if (gate.accepting) AppLog.w(TAG, "Shizuku logcat ended: ${t.message ?: t.javaClass.simpleName}")
            }
        } finally {
            runCatching { child?.destroy() }
            synchronized(this) {
                process = null
                input = null
                cleanUpCapture(app)
                if (gate.closed()) refresh(app)
            }
        }
    }

    private fun cleanUpCapture(app: Context) {
        cancelPendingRead()
        CopyReader.cancel()
        if (!listenerRegistered) return
        listenerRegistered = false
        main.post {
            runCatching { app.getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(listener) }
        }
    }

    @Synchronized
    private fun cancelPendingRead() {
        pendingRead?.let { main.removeCallbacks(it) }
        pendingRead = null
    }

    @Synchronized
    private fun changed(ctx: Context) {
        if (!gate.accepting || CopyRules.isWithinOwnCopy(SystemClock.elapsedRealtime(), ownAtMs)) return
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
