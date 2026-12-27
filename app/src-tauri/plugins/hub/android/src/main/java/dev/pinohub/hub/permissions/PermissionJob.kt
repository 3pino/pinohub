package dev.pinohub.hub.permissions

import android.app.job.JobParameters
import android.app.job.JobService
import dev.pinohub.hub.Hub

/** The periodic job of [PermissionNotices.schedule]. Runs in the core's process (no `android:process`). */
class PermissionJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        Hub.init(this)
        PermissionNotices.check(this) { jobFinished(params, false) }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean = false
}
