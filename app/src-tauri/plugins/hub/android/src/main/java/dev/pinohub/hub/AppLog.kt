package dev.pinohub.hub

import android.util.Log
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * The hub's own event log (service start/stop, errors, network switches, crashes), kept in a
 * file so it survives a process death. The core writes its own log (TunnelPaths.log); the
 * report puts both side by side.
 */
object AppLog {
    private const val MAX_BYTES = 256 * 1024L
    private var logPath: File? = null
    /** Marks the lines of the screen's process (`[ui] `); the core's lines have none. */
    private var prefix = ""
    private val fmt = SimpleDateFormat("yyyy-MM-dd HH:mm:ss.SSS", Locale.US)

    fun init(filesDir: File, linePrefix: String = "") {
        logPath = File(filesDir, "hub.log")
        prefix = linePrefix
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { t, e ->
            runCatching { write("E", "CRASH in thread ${t.name}: ${Log.getStackTraceString(e)}") }
            previous?.uncaughtException(t, e)
        }
    }

    fun file(): File? = logPath

    fun i(tag: String, msg: String) {
        Log.i(tag, msg)
        write("I", "$tag: $msg")
    }

    fun w(tag: String, msg: String, t: Throwable? = null) {
        Log.w(tag, msg, t)
        write("W", "$tag: $msg" + (t?.let { "\n" + Log.getStackTraceString(it) } ?: ""))
    }

    fun e(tag: String, msg: String, t: Throwable? = null) {
        Log.e(tag, msg, t)
        write("E", "$tag: $msg" + (t?.let { "\n" + Log.getStackTraceString(it) } ?: ""))
    }

    @Synchronized
    private fun write(level: String, line: String) {
        val path = logPath ?: return
        runCatching {
            if (path.length() > MAX_BYTES) {
                val old = File(path.path + ".1")
                old.delete()
                path.renameTo(old)
            }
            path.appendText("${fmt.format(Date())} $level $prefix$line\n")
        }
    }
}
