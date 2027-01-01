package dev.pinohub.hub

import android.app.ActivityManager
import android.content.Context
import android.os.Debug

object ProcessMemory {
    /** Sizes in kB; -1 when Android did not say. */
    data class Entry(
        val name: String,
        val pid: Int,
        val importance: Int,
        val pssKb: Int,
        val javaKb: Int,
        val nativeKb: Int,
        val graphicsKb: Int,
        val codeKb: Int,
    )

    fun read(context: Context): List<Entry> {
        val am = context.getSystemService(ActivityManager::class.java) ?: return emptyList()
        // For an ordinary app, Android lists only its own processes here
        val procs = am.runningAppProcesses.orEmpty().filter { it.uid == android.os.Process.myUid() }
        if (procs.isEmpty()) return emptyList()
        val infos = runCatching { am.getProcessMemoryInfo(procs.map { it.pid }.toIntArray()) }.getOrNull()
        return procs.mapIndexed { i, p ->
            val m: Debug.MemoryInfo? = infos?.getOrNull(i)
            Entry(
                name = p.processName,
                pid = p.pid,
                importance = p.importance,
                pssKb = m?.totalPss ?: -1,
                javaKb = m.stat("summary.java-heap"),
                nativeKb = m.stat("summary.native-heap"),
                graphicsKb = m.stat("summary.graphics"),
                codeKb = m.stat("summary.code"),
            )
        }.sortedBy { it.name }
    }

    private fun Debug.MemoryInfo?.stat(key: String): Int = this?.getMemoryStat(key)?.toIntOrNull() ?: -1

    fun render(entries: List<Entry>, packageName: String): String {
        if (entries.isEmpty()) return "(unknown)"
        return entries.joinToString("\n") { e ->
            val role = when {
                e.name == packageName -> "core"
                e.name.endsWith(":ui") -> "screen"
                e.name.endsWith(":sync") -> "sync"
                else -> "other"
            }
            "${e.name} ($role, pid ${e.pid}, ${importanceName(e.importance)}): pss ${mb(e.pssKb)}" +
                " (java ${mb(e.javaKb)}, native ${mb(e.nativeKb)}, graphics ${mb(e.graphicsKb)}, code ${mb(e.codeKb)})"
        }
    }

    private fun mb(kb: Int): String = if (kb < 0) "?" else "%.1fMB".format(java.util.Locale.US, kb / 1024.0)

    private fun importanceName(i: Int): String = when {
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND -> "foreground"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE -> "foreground service"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE -> "visible"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_SERVICE -> "service"
        i <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_CACHED -> "cached"
        else -> "gone ($i)"
    }
}
