package dev.pinohub.hub.installer

import android.content.Context
import android.content.pm.PackageManager
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import rikka.shizuku.Shizuku
import rikka.shizuku.ShizukuRemoteProcess
import java.util.concurrent.TimeUnit

/**
 * Commands with the shell's rights (the same as `adb shell`) through Shizuku, or a compatible
 * server (Shizuku-Next, Shizuku+, Porter's compatibility app): they all answer the Shizuku API
 * under `moe.shizuku.privileged.api`.
 */
object ShizukuShell {
    private const val TAG = "ShizukuShell"
    private const val REQUEST_CODE = 7301

    /** The package that answers the Shizuku API (stock Shizuku and the drop-in forks). */
    const val SHIZUKU_PKG = "moe.shizuku.privileged.api"

    /** Shizuku+ keeps its main app under its own package (with a compatibility app above). */
    const val SHIZUKU_PLUS_PKG = "af.shizuku.plus.api"

    enum class State(val code: String) {
        /** No Shizuku-compatible app is installed. */
        NOT_INSTALLED("not_installed"),

        /** Installed, but the server is not running (it stops on every reboot without root). */
        NOT_RUNNING("not_running"),

        /** Running, but too old for this API. */
        TOO_OLD("too_old"),

        /** Running; pinohub is not allowed yet. */
        NO_PERMISSION("no_permission"),

        /** Pinohub was denied with "don't ask again": allow it in the Shizuku app. */
        DENIED("denied"),
        READY("ready"),
    }

    data class Result(val exitCode: Int, val output: String) {
        val ok get() = exitCode == 0
    }

    fun installedManager(ctx: Context): String? =
        listOf(SHIZUKU_PKG, SHIZUKU_PLUS_PKG).firstOrNull { Companions.installed(ctx, it) }

    fun state(ctx: Context): State {
        val running = try {
            Shizuku.pingBinder()
        } catch (_: Throwable) {
            false
        }
        if (!running) return if (installedManager(ctx) == null) State.NOT_INSTALLED else State.NOT_RUNNING
        return try {
            when {
                Shizuku.isPreV11() -> State.TOO_OLD
                Shizuku.checkSelfPermission() == PackageManager.PERMISSION_GRANTED -> State.READY
                Shizuku.shouldShowRequestPermissionRationale() -> State.DENIED
                else -> State.NO_PERMISSION
            }
        } catch (_: Throwable) {
            State.NOT_RUNNING
        }
    }

    /** What the running server runs as: "root" (uid 0), "adb" (uid 2000, the shell), or the uid; null when not running. */
    fun runsAs(): String? = try {
        if (!Shizuku.pingBinder()) {
            null
        } else {
            when (val uid = Shizuku.getUid()) {
                0 -> "root"
                2000 -> "adb"
                else -> "uid $uid"
            }
        }
    } catch (_: Throwable) {
        null
    }

    /** Asks for the permission (Shizuku shows its dialog). `done` gets the new state, on any thread. */
    fun requestPermission(ctx: Context, done: (State) -> Unit) {
        val now = state(ctx)
        if (now != State.NO_PERMISSION) return done(now)
        try {
            lateinit var listener: Shizuku.OnRequestPermissionResultListener
            listener = Shizuku.OnRequestPermissionResultListener { code, _ ->
                if (code != REQUEST_CODE) return@OnRequestPermissionResultListener
                Shizuku.removeRequestPermissionResultListener(listener)
                done(state(ctx))
            }
            Shizuku.addRequestPermissionResultListener(listener)
            Shizuku.requestPermission(REQUEST_CODE)
        } catch (t: Throwable) {
            AppLog.w(TAG, "permission request failed", t)
            done(state(ctx))
        }
    }

    /**
     * Runs a command as the shell user and waits for it. Blocks: call off the main thread.
     * [stdin], when given, is written to the process and closed.
     */
    fun exec(args: List<String>, timeoutSeconds: Long = 300, stdin: ((java.io.OutputStream) -> Unit)? = null): Result {
        // newProcess is hidden (Shizuku recommends a UserService), but running `pm` once is all we need.
        val m = Shizuku::class.java.getDeclaredMethod(
            "newProcess", Array<String>::class.java, Array<String>::class.java, String::class.java,
        )
        m.isAccessible = true
        val process = m.invoke(null, args.toTypedArray(), null, null) as ShizukuRemoteProcess
        val output = StringBuilder()
        val reader = Thread {
            runCatching { process.inputStream.bufferedReader().forEachLine { synchronized(output) { output.appendLine(it) } } }
        }.apply { start() }
        val errReader = Thread {
            runCatching { process.errorStream.bufferedReader().forEachLine { synchronized(output) { output.appendLine(it) } } }
        }.apply { start() }
        try {
            if (stdin != null) process.outputStream.use { stdin(it) } else process.outputStream.close()
        } catch (t: Throwable) {
            AppLog.w(TAG, "writing to ${args.firstOrNull()} failed", t)
        }
        // Not Process.waitFor(timeout): it polls exitValue(), which Shizuku answers with an
        // IllegalArgumentException (not IllegalThreadStateException) while the process runs.
        if (!process.waitForTimeout(timeoutSeconds, TimeUnit.SECONDS)) {
            process.destroy()
            return Result(-1, "timed out")
        }
        reader.join(2000)
        errReader.join(2000)
        return Result(process.exitValue(), synchronized(output) { output.toString().trim() })
    }
}
