package dev.pinohub.hub.sync

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub

/** The periodic job of Pinohub Sync: what no push or watcher told of is found. Runs in the sync's process. */
class SyncJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        Hub.init(this)
        SyncEngine.wake(this) { jobFinished(params, false) }
        return true
    }

    override fun onStopJob(params: JobParameters): Boolean = false

    companion object {
        /** Recovery's job is 0x706e, the permissions' 0x7070. */
        private const val JOB_ID = 0x7071

        /** The shortest period the system takes. */
        private const val PERIOD_MS = 15 * 60 * 1000L

        /** The job runs while there is a sync folder. From either process. */
        fun schedule(ctx: Context, wanted: Boolean) {
            runCatching {
                val scheduler = ctx.getSystemService(JobScheduler::class.java) ?: return
                if (!wanted) return scheduler.cancel(JOB_ID)
                if (scheduler.getPendingJob(JOB_ID)?.intervalMillis == PERIOD_MS) return
                val job = JobInfo.Builder(JOB_ID, ComponentName(ctx, SyncJob::class.java))
                    .setPeriodic(PERIOD_MS)
                    .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                    .setPersisted(true)
                    .build()
                scheduler.schedule(job)
            }.onFailure { AppLog.w("Sync", "could not schedule the job", it) }
        }
    }
}
