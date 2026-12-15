package dev.pinohub.hub.tunnel

import dev.pinohub.hub.AppLog

/**
 * Who ended the process. `ApplicationExitInfo` says EXIT_SELF with exit code 0 when code in the
 * process called `System.exit(0)` (or the Go core called `os.Exit(0)`), but not who. A JVM
 * shutdown hook runs when Java's `System.exit` is called, and at that moment the calling thread
 * is still inside `System.exit`, so its stack names the caller. If the hook does not write
 * anything and the process still ended that way, the exit came from native code (the Go core).
 */
object ExitTrace {
    @Volatile
    private var installed = false

    @Synchronized
    fun install() {
        if (installed) return
        installed = true
        Runtime.getRuntime().addShutdownHook(
            Thread({ runCatching { AppLog.w("ExitTrace", "System.exit was called; callers:\n${callers()}") } }, "pinohub-exit-trace"),
        )
    }

    /** The threads that are inside `System.exit`, with where they came from. */
    fun callers(stacks: Map<Thread, Array<StackTraceElement>> = Thread.getAllStackTraces()): String {
        val found = stacks.entries.filter { (_, frames) -> frames.any(::isExitFrame) }
        if (found.isEmpty()) return "(no thread is inside System.exit)"
        return found.joinToString("\n") { (thread, frames) ->
            "\"${thread.name}\"\n" + frames.take(16).joinToString("\n") { "    at $it" }
        }
    }

    private fun isExitFrame(f: StackTraceElement): Boolean =
        f.methodName == "exit" && (f.className == "java.lang.System" || f.className == "java.lang.Runtime" || f.className == "java.lang.Shutdown")
}
