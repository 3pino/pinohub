package dev.pinohub.hub.installer

import java.io.File

/**
 * The install each app asked pinohub for, by package: what a request does with it, and when the APK held for
 * `update_install` is let go (development/link.md, "更新を頼む"). No Android API, so it is tested on the JVM
 * ([AppUpdates] does the work).
 */
class UpdateJobs(private val now: () -> Long = System::currentTimeMillis) {
    data class Job(
        val tag: String,
        /** `downloading`, `downloaded` (held for `update_install`), `installing`, `done` or `failed`. */
        val state: String,
        /** Asked by `update` or `update_install`: installed once it is here, else held. */
        val install: Boolean = false,
        val downloaded: Long = 0,
        val total: Long = -1,
        /** The [Installer.Failure] code when [state] is `failed`. */
        val error: String = "",
        /** The APK, once it is here: held, or being installed. */
        val apk: File? = null,
        val heldAt: Long = 0,
    ) {
        val running get() = state == DOWNLOADING || state == INSTALLING
    }

    /** What a request does. */
    sealed class Step {
        /** Start the work: install [apk], or download when it is null. */
        data class Start(val apk: File? = null) : Step()

        /** It is under way or done already: answer ok, and start nothing. */
        object Going : Step()

        data class Refused(val reason: String) : Step()
    }

    private val jobs = HashMap<String, Job>()

    /** The app's job; null when there is none, or when the held APK is gone. */
    @Synchronized
    fun get(pkg: String): Job? {
        val job = jobs[pkg]
        if (job != null && job.state == DOWNLOADED && job.apk?.isFile != true) {
            jobs.remove(pkg)
            return null
        }
        return job
    }

    /** `update_download` and, with [install], `update`. Another tag's held APK is let go: the newer request wins. */
    @Synchronized
    fun download(pkg: String, tag: String, install: Boolean): Step {
        val job = get(pkg)
        if (job != null && job.running) {
            if (job.tag != tag) return Step.Refused("busy")
            // `update` while `update_download` runs: install it once it is here
            if (install && !job.install) jobs[pkg] = job.copy(install = true)
            return Step.Going
        }
        if (job != null && job.state == DOWNLOADED && job.tag == tag) {
            return if (install) Step.Start(startInstall(pkg, job)) else Step.Going
        }
        job?.apk?.delete()
        jobs[pkg] = Job(tag, DOWNLOADING, install)
        return Step.Start()
    }

    /** `update_install`. */
    @Synchronized
    fun install(pkg: String, tag: String): Step {
        val job = get(pkg)
        if (job == null || job.tag != tag) return Step.Refused("not_downloaded")
        // Installing, or waiting for its turn
        if (job.running && job.apk != null) return Step.Going
        if (job.state != DOWNLOADED) return Step.Refused("not_downloaded")
        return Step.Start(startInstall(pkg, job))
    }

    /**
     * From here `downloading` until `pm install` begins (not `downloaded`: the app gives up on that; not yet
     * `installing`: the app saves once more when it reads that).
     */
    private fun startInstall(pkg: String, job: Job): File {
        jobs[pkg] = job.copy(state = DOWNLOADING, install = true)
        return job.apk!!
    }

    @Synchronized
    fun progress(pkg: String, downloaded: Long, total: Long) {
        jobs[pkg]?.let { jobs[pkg] = it.copy(downloaded = downloaded, total = total) }
    }

    /** The download is over: true when it is to be installed now, else it is held. */
    @Synchronized
    fun fetched(pkg: String, apk: File): Boolean {
        val job = jobs[pkg] ?: return false
        val state = if (job.install) DOWNLOADING else DOWNLOADED
        jobs[pkg] = job.copy(state = state, downloaded = apk.length(), total = apk.length(), apk = apk, heldAt = now())
        return job.install
    }

    @Synchronized
    fun installing(pkg: String) {
        jobs[pkg]?.let { jobs[pkg] = it.copy(state = INSTALLING) }
    }

    @Synchronized
    fun done(pkg: String) {
        jobs[pkg]?.let { jobs[pkg] = Job(it.tag, DONE) }
    }

    @Synchronized
    fun failed(pkg: String, code: String) {
        jobs[pkg]?.let { jobs[pkg] = Job(it.tag, FAILED, error = code) }
    }

    /** Lets go what has been held for more than [HELD_MS], or what [wanted] says the app can no longer take. */
    @Synchronized
    fun sweep(wanted: (pkg: String, tag: String) -> Boolean) {
        for (pkg in jobs.keys.toList()) {
            val job = get(pkg) ?: continue
            if (job.state == DOWNLOADED && (now() - job.heldAt > HELD_MS || !wanted(pkg, job.tag))) {
                jobs.remove(pkg)?.apk?.delete()
            }
        }
    }

    /** Whether any app's update is being downloaded or installed. */
    @Synchronized
    fun running(): Boolean = jobs.values.any { it.running }

    companion object {
        const val DOWNLOADING = "downloading"
        const val DOWNLOADED = "downloaded"
        const val INSTALLING = "installing"
        const val DONE = "done"
        const val FAILED = "failed"
        const val HELD_MS = 24 * 60 * 60_000L
    }
}
