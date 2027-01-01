package dev.pinohub.hub.share

import android.content.Context
import dev.pinohub.hub.AppLog
import rikka.shizuku.Shizuku
import java.util.concurrent.Executors

/**
 * The process of [VirtualInput], started through Shizuku with the shell's rights. Lines given before it is ready
 * wait in its stdin. [onLine] gets what it says, [onClosed] that it ended (also after [close]). Both are told which
 * process it was, on a thread which is not the caller's, and may come before the constructor returns.
 */
class VirtualDevices(
    ctx: Context,
    private val onLine: (VirtualDevices, String) -> Unit,
    private val onClosed: (VirtualDevices) -> Unit,
) {
    private val apk = ctx.applicationInfo.sourceDir
    private val writer = Executors.newSingleThreadExecutor { Thread(it, "pinohub-share-input") }
    private var process: java.lang.Process? = null

    init {
        writer.execute {
            runCatching { start() }.onFailure {
                AppLog.w(TAG, "no virtual input: ${(it.cause ?: it).javaClass.simpleName}")
                onClosed(this)
            }
        }
    }

    private fun start() {
        // Hidden in Shizuku's API, as [dev.pinohub.hub.copy.CopyWatch] uses it: a process whose stdin stays open
        val start = Shizuku::class.java.getDeclaredMethod(
            "newProcess", Array<String>::class.java, Array<String>::class.java, String::class.java,
        ).apply { isAccessible = true }
        // stderr goes with stdout: nothing else reads it, and a full pipe would stop the process
        val command = "CLASSPATH='${apk.replace("'", "'\\''")}' exec app_process /system/bin " +
            "${VirtualInput::class.java.name} 2>&1"
        val started = start.invoke(null, arrayOf("sh", "-c", command), null, null) as java.lang.Process
        process = started
        Thread({
            runCatching { started.inputStream.bufferedReader().forEachLine { onLine(this, it) } }
            onClosed(this)
        }, "pinohub-share-output").apply { isDaemon = true }.start()
    }

    fun send(line: String) {
        // A write which fails means the process ended, which its output tells
        runCatching {
            writer.execute {
                runCatching {
                    process?.outputStream?.apply {
                        write("$line\n".toByteArray())
                        flush()
                    }
                }
            }
        }
    }

    /** The process sees its stdin close, lifts what is held and removes the devices. */
    fun close() {
        runCatching {
            writer.execute { runCatching { process?.outputStream?.close() } }
            writer.shutdown()
        }
    }

    private companion object {
        const val TAG = "Share"
    }
}
