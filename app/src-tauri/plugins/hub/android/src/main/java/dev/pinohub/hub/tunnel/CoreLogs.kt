package dev.pinohub.hub.tunnel

import java.io.File

/**
 * The core's log of the run that ended without a clean stop. `core.log` is the last words of a
 * run that died (the system killed it, it ended itself, the stop hung), but the next start used
 * to overwrite it, and a restart after an update (three starts within a minute) pushed it out
 * of the one "previous run" slot before anyone could read it.
 *
 * A marker file exists while a core runs ([TunnelPaths.running]); a clean stop removes it. When
 * the next start finds it, the run ended unexpectedly and its log goes to `core.lost.N.log`
 * (newest 3 are kept), unless Android says why it ended and the reason explains itself
 * (the user's stop, an update).
 */
object CoreLogs {
    const val KEEP = 3

    /** `ApplicationExitInfo` reasons that explain themselves: USER_REQUESTED, USER_STOPPED, PACKAGE_STATE_CHANGE, PACKAGE_UPDATED. */
    private val EXPLAINED = setOf(10, 11, 15, 16)

    /** Slack between the log's last write and the exit's time (the clocks of two files). */
    private const val CLOCK_SLACK_MS = 5_000L

    /**
     * Called before a new run writes `core.log`: files the finished run's log under `prev`, or
     * under `lost` when that run ended unexpectedly. [lastExit] is the newest exit of this app's
     * core process that Android remembers (null before Android 11).
     */
    fun archive(paths: TunnelPaths, lastExit: ExitReasons.Entry?) {
        val log = paths.log
        val unexpected = paths.running.exists() && !explains(lastExit, log.lastModified())
        paths.running.delete()
        if (log.length() == 0L) return
        if (unexpected) {
            paths.lostLog(KEEP).delete()
            for (n in KEEP - 1 downTo 1) {
                val from = paths.lostLog(n)
                if (from.exists()) from.renameTo(paths.lostLog(n + 1))
            }
            log.renameTo(paths.lostLog(1))
        } else {
            paths.prevLog.delete()
            log.renameTo(paths.prevLog)
        }
    }

    /** An exit that happened after the log's last line and is of a kind that needs no more looking into. */
    private fun explains(exit: ExitReasons.Entry?, logModified: Long): Boolean =
        exit != null && exit.reason in EXPLAINED && exit.time >= logModified - CLOCK_SLACK_MS

    /** The kept logs of runs that ended unexpectedly, newest first. */
    fun lost(paths: TunnelPaths): List<File> =
        (1..KEEP).map { paths.lostLog(it) }.filter { it.length() > 0 }

    /**
     * The log of the run before. Right after the move, that run wrote in the folder left behind ([old]): until a run
     * of [paths] is filed, it is the one.
     */
    fun previous(paths: TunnelPaths, old: TunnelPaths?): File =
        if (old == null || paths.prevLog.exists() || lost(paths).isNotEmpty()) paths.prevLog else old.log

    /** Deletes the logs and crash reports of a folder that no core writes in (the one left behind). */
    fun delete(paths: TunnelPaths) {
        paths.log.delete()
        paths.prevLog.delete()
        for (n in 1..KEEP) paths.lostLog(n).delete()
        paths.crashReports.deleteRecursively()
        paths.crashOutput.delete()
    }
}
