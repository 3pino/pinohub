package dev.pinohub.hub.tunnel

import android.app.job.JobParameters
import android.app.job.JobService
import dev.pinohub.hub.Hub

/** The periodic job of [Recovery]. Runs in the core's process (no `android:process`); quick, so on the main thread. */
class RecoveryJob : JobService() {
    override fun onStartJob(params: JobParameters): Boolean {
        Hub.init(this)
        runCatching {
            Recovery.tick(
                wantRunning = TunnelSettings(this).wantRunning,
                state = TunnelService.state,
                lastError = TunnelService.lastError,
                store = Recovery.Prefs(this),
                now = System.currentTimeMillis(),
                start = { TunnelService.start(this) },
                cancel = { Recovery.cancel(this) },
            )
        }
        return false
    }

    override fun onStopJob(params: JobParameters): Boolean = false
}
