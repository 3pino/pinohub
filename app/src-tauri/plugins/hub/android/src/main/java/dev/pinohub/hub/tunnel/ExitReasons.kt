package dev.pinohub.hub.tunnel

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import dev.pinohub.hub.AppLog
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * Why this app's process ended before (Android 11+ keeps the last few). Without it, "pinohub
 * stopped by itself" cannot be told apart: the system killed it for memory, the user swiped it
 * away, the core crashed, or another VPN took over.
 */
object ExitReasons {
    /** The name of an `ApplicationExitInfo.REASON_*` value (numbers, so that newer ones work on older SDKs too). */
    fun reasonName(reason: Int): String = when (reason) {
        0 -> "UNKNOWN"
        1 -> "EXIT_SELF (the app ended itself)"
        2 -> "SIGNALED (killed by a signal)"
        3 -> "LOW_MEMORY (the system ran out of memory)"
        4 -> "CRASH (a Java/Kotlin exception)"
        5 -> "CRASH_NATIVE (the core or a library crashed)"
        6 -> "ANR (not responding)"
        7 -> "INITIALIZATION_FAILURE"
        8 -> "PERMISSION_CHANGE"
        9 -> "EXCESSIVE_RESOURCE_USAGE"
        10 -> "USER_REQUESTED (the user stopped it)"
        11 -> "USER_STOPPED (force stop or swiped away)"
        12 -> "DEPENDENCY_DIED"
        13 -> "OTHER (the system's own decision)"
        14 -> "FREEZER (frozen by the system)"
        15 -> "PACKAGE_STATE_CHANGE"
        16 -> "PACKAGE_UPDATED"
        else -> "reason $reason"
    }

    /** What the user can do about it, for the reasons that are in our reach; null when nothing. */
    fun hint(reason: Int): String? = when (reason) {
        1 -> "the process called exit() itself (no Java exception, no signal): a Go core fatal error ends this way (exit code 2); see 'core crash reports' in this report"
        2 -> "killed by a signal: our stop watchdog (the hub log has 'did not finish') or the system"
        3 -> "memory pressure: the system kills the biggest background processes first"
        5 -> "a native crash: see 'core crash reports' in this report"
        9, 13, 14 -> "the system's background limits (battery, standby bucket, freezer)"
        else -> null
    }

    data class Entry(
        val time: Long,
        val reason: Int,
        val description: String,
        val importance: Int,
        val pssKb: Long,
        val rssKb: Long,
        /** EXIT_SELF: the exit code; SIGNALED: the signal number. */
        val status: Int = 0,
    )

    /** One line of the report. */
    fun render(e: Entry, fmt: SimpleDateFormat = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US)): String {
        val sb = StringBuilder("${fmt.format(Date(e.time))}  ${reasonName(e.reason)}")
        when (e.reason) {
            1 -> sb.append(" exit code ${e.status}")
            2 -> sb.append(" signal ${e.status}")
        }
        if (e.description.isNotBlank()) sb.append(" \"${e.description}\"")
        sb.append("  importance=${importanceName(e.importance)}  pss=${e.pssKb / 1024}MB rss=${e.rssKb / 1024}MB")
        hint(e.reason)?.let { sb.append("\n    => $it") }
        return sb.toString()
    }

    fun importanceName(i: Int): String = when {
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND -> "foreground"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE -> "foreground service"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE -> "visible"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_SERVICE -> "service"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED -> "cached"
        else -> "gone ($i)"
    }

    /** Newest first. Empty before Android 11. */
    fun list(context: Context, max: Int = 12): List<Entry> {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return emptyList()
        val am = context.getSystemService(ActivityManager::class.java) ?: return emptyList()
        return runCatching {
            am.getHistoricalProcessExitReasons(context.packageName, 0, max)
                .filter { it.processName == context.packageName }
                .map { it.toEntry() }
        }.getOrDefault(emptyList())
    }

    private fun ApplicationExitInfo.toEntry() =
        Entry(timestamp, reason, description ?: "", importance, pss, rss, status)

    /** Writes the exits that happened since the last call into the hub log (so they sit beside the service's own lines). */
    fun logNew(context: Context) {
        val prefs = context.getSharedPreferences("pinohub_exit", Context.MODE_PRIVATE)
        val seen = prefs.getLong("seen", 0)
        val fresh = list(context).filter { it.time > seen }.sortedBy { it.time }
        if (fresh.isEmpty()) return
        fresh.forEach { AppLog.w("ExitReasons", "the previous process ended: ${render(it)}") }
        prefs.edit().putLong("seen", fresh.last().time).apply()
    }

    fun report(context: Context): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return "(Android 10 and older do not keep this)"
        val all = list(context)
        return if (all.isEmpty()) "(none kept)" else all.joinToString("\n") { render(it) }
    }
}
