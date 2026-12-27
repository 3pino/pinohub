package dev.pinohub.hub.sync

import android.app.job.JobParameters
import android.app.job.JobService
import dev.pinohub.hub.Hub

/** The periodic job of [SyncCore]: what no push or watcher told of is found. Runs in the core's process. */
class SyncJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        Hub.init(this)
        SyncCore.wake(this) { jobFinished(params, false) }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean = false
}
