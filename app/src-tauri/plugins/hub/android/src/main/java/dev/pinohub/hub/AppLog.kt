package dev.pinohub.hub

import android.content.Context
import dev.threepino.diag.CrashHandler
import dev.threepino.diag.NativeLog
import java.util.concurrent.atomic.AtomicInteger

/**
 * Pinohub's Kotlin log (service start/stop, errors, network switches), written by both processes to the diagnostic
 * log that tauri-kit's `NativeLog` keeps (`<filesDir>/3pino-works/pinohub/logs/native.log`; it locks the file, so
 * the two processes can write it). The core's lines are marked `[core]`, the screen's `[ui]`; uncaught exceptions go
 * to `crash.log` there. The core's own log is another file (TunnelPaths.log); the diagnostic report has both
 * (development/diagnostics.md).
 *
 * `NativeLog` thins out a line it has just written. A line about a change of state (connected or lost, the network
 * switched, a copy sent or not, the VPN revoked) is written with `change = true`: it gets this process's next number,
 * so it is never the same line twice. `NativeLog`'s limit of 60 lines in 10 seconds still holds.
 *
 * Never write clip contents or names of files that are sent or saved. An exception is written as its class and
 * frames: its message can quote the input (`org.json` quotes the whole text) or name a file. Ask for the message
 * ([w] and [e] with `withMessage`) only where it cannot.
 */
object AppLog {
    private const val APP_ID = "pinohub"

    /** A line of the log holds 2000 characters: a longer message goes out in parts. */
    private const val CHUNK_CHARS = 1800

    /** Applied to a message before it is written; set in the core's process, where the secrets are. */
    @Volatile
    var mask: (String) -> String = { it }

    fun init(context: Context, processTag: String, version: String) {
        NativeLog.init(context, APP_ID, processTag, logcatTag = APP_ID)
        CrashHandler.install(context.filesDir, APP_ID, version, processTag)
    }

    private val changes = AtomicInteger()

    fun i(tag: String, msg: String, change: Boolean = false) {
        chunks(written(msg, change)).forEach { NativeLog.i(tag, it) }
    }

    fun w(tag: String, msg: String, t: Throwable? = null, withMessage: Boolean = false, change: Boolean = false) {
        chunks(written(text(msg, t, withMessage), change)).forEachIndexed { i, part -> NativeLog.w(tag, part, t.takeIf { i == 0 }) }
    }

    fun e(tag: String, msg: String, t: Throwable? = null, withMessage: Boolean = false, change: Boolean = false) {
        chunks(written(text(msg, t, withMessage), change)).forEachIndexed { i, part -> NativeLog.e(tag, part, t.takeIf { i == 0 }) }
    }

    /** [msg] as it is written: masked, and numbered when it is about a change of state. */
    private fun written(msg: String, change: Boolean): String {
        val masked = mask(msg)
        return if (change) "$masked #${changes.incrementAndGet()}" else masked
    }

    internal fun text(msg: String, t: Throwable?, withMessage: Boolean): String {
        val said = t?.message
        return if (withMessage && !said.isNullOrEmpty()) "$msg ($said)" else msg
    }

    /** [msg] as lines of at most [max] characters: its own lines joined by ` | ` while they fit. */
    internal fun chunks(msg: String, max: Int = CHUNK_CHARS): List<String> {
        val parts = mutableListOf<String>()
        val part = StringBuilder()
        for (line in msg.lineSequence().filter { it.isNotBlank() }.flatMap { it.chunked(max).asSequence() }) {
            if (part.isNotEmpty() && part.length + 3 + line.length > max) {
                parts += part.toString()
                part.clear()
            }
            if (part.isNotEmpty()) part.append(" | ")
            part.append(line)
        }
        if (part.isNotEmpty() || parts.isEmpty()) parts += part.toString()
        return parts
    }
}
