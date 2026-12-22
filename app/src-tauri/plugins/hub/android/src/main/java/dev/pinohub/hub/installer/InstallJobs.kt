package dev.pinohub.hub.installer

import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.locks.ReentrantLock

/**
 * Tracks in-flight installs from Pinohub's apps screen and serializes the `pm install` step so
 * downloads run in parallel while only one install uses Shizuku at a time.
 */
object InstallJobs {
    const val DOWNLOADING = "downloading"
    const val WAITING = "waiting"
    const val INSTALLING = "installing"

    private val states = ConcurrentHashMap<String, String>()
    private val installLock = ReentrantLock(true)
    private val busyDirs = ConcurrentHashMap.newKeySet<String>()

    /** Marks [id] as downloading. Returns false when [id] is already running. */
    fun begin(id: String): Boolean = states.putIfAbsent(id, DOWNLOADING) == null

    fun setPhase(id: String, phase: String) {
        states.computeIfPresent(id) { _, _ -> phase }
    }

    fun end(id: String) {
        states.remove(id)
    }

    fun snapshot(): Map<String, String> = states.toMap()

    /**
     * Runs [block] while it alone uses the download folder [dir]: each install empties its folder
     * first, so a second install of the same app (or companion) must not empty it under the first,
     * between its check of the APK and `pm install`. Throws [Installer.Failure] `busy` when another
     * install uses [dir].
     */
    fun <T> withDir(dir: String, block: () -> T): T {
        if (!busyDirs.add(dir)) throw Installer.Failure("busy", "このアプリのインストールを実行中です")
        try {
            return block()
        } finally {
            busyDirs.remove(dir)
        }
    }

    /**
     * Runs [block] while holding the single install lock. Calls [onWait] only when another
     * install already holds the lock.
     */
    fun <T> withInstallLock(onWait: () -> Unit = {}, block: () -> T): T {
        if (!installLock.tryLock()) {
            onWait()
            installLock.lock()
        }
        try {
            return block()
        } finally {
            installLock.unlock()
        }
    }
}
