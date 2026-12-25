package dev.pinohub.hub.tunnel

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import dev.pinohub.hub.AppLog

/**
 * The safety net under `START_STICKY`: a periodic job that starts the service again when the user
 * wants it running (`wantRunning`) and it is not. The system does not always bring a service back
 * after the process ended (an EXIT_SELF at 06:00 left pinohub stopped for hours until the app was
 * opened), and nothing else wakes the process up again.
 *
 * The job runs in the core's process ([RecoveryJob]); a job that finds the core running only
 * notes the time. Starting the service from the background is allowed for an app the user has
 * exempted from battery optimizations; for any other the system may refuse, which is logged and
 * shown in the report.
 */
object Recovery {
    private const val TAG = "Recovery"

    /** A job id of this app's own (the letters "pn"). */
    const val JOB_ID = 0x706e

    /** The shortest period the system allows. */
    const val PERIOD_MS = 15 * 60 * 1000L

    /**
     * Starts in a row (the job never saw the core running in between) before giving up. A start
     * that fails every time (no VPN permission, say) must not be tried for ever.
     */
    const val MAX_ATTEMPTS = 3

    enum class Action { NOTHING, CANCEL_JOB, START, GIVE_UP }

    /** What the job does. Pure, so that it can be tested. */
    fun decide(wantRunning: Boolean, state: CoreState, lastError: String, attempts: Int): Action = when {
        !wantRunning -> Action.CANCEL_JOB
        state != CoreState.Stopped -> Action.NOTHING
        // This process has seen the start fail; trying the same again says nothing new
        lastError.isNotEmpty() -> Action.NOTHING
        attempts >= MAX_ATTEMPTS -> Action.GIVE_UP
        else -> Action.START
    }

    /** What the job remembers, for the report. */
    interface Store {
        var attempts: Int
        var lastRunAt: Long
        var lastRun: String
        var lastStartAt: Long
    }

    /** One run of the job. [start] asks the system to start the service; it may throw when the system refuses. */
    fun tick(
        wantRunning: Boolean,
        state: CoreState,
        lastError: String,
        store: Store,
        now: Long,
        start: () -> Unit,
        cancel: () -> Unit,
    ): Action {
        val action = decide(wantRunning, state, lastError, store.attempts)
        store.lastRunAt = now
        when (action) {
            Action.NOTHING -> {
                if (state == CoreState.Running) store.attempts = 0
                store.lastRun = if (lastError.isNotEmpty() && state == CoreState.Stopped) {
                    "core stopped after an error ($lastError); not started again"
                } else {
                    "core ${state.name.lowercase()}"
                }
            }
            Action.CANCEL_JOB -> {
                cancel()
                store.lastRun = "not wanted running; the job is cancelled"
            }
            Action.GIVE_UP -> {
                if (store.lastRun.startsWith("gave up")) return action
                store.lastRun = "gave up: started ${store.attempts} times, the core never ran in between"
                AppLog.w(TAG, store.lastRun, change = true)
            }
            Action.START -> {
                store.attempts += 1
                store.lastStartAt = now
                AppLog.w(TAG, "the core is stopped but wanted running: starting the service (try ${store.attempts} of $MAX_ATTEMPTS)", change = true)
                store.lastRun = "core stopped but wanted: asked the system to start the service (try ${store.attempts})"
                try {
                    start()
                } catch (t: Throwable) {
                    store.lastRun = "core stopped but wanted: the system refused to start the service (${t.javaClass.simpleName})"
                    AppLog.e(TAG, "the system refused to start the service", t, withMessage = true, change = true)
                }
            }
        }
        return action
    }

    /** Makes sure the job is scheduled (once; the system keeps it across reboots). */
    fun schedule(context: Context) {
        runCatching {
            val scheduler = context.getSystemService(JobScheduler::class.java) ?: return
            if (scheduler.getPendingJob(JOB_ID)?.intervalMillis == PERIOD_MS) return
            val job = JobInfo.Builder(JOB_ID, ComponentName(context, RecoveryJob::class.java))
                .setPeriodic(PERIOD_MS)
                .setPersisted(true)
                .build()
            val result = scheduler.schedule(job)
            AppLog.i(TAG, "scheduled the job, every ${PERIOD_MS / 60_000} min: ${if (result == JobScheduler.RESULT_SUCCESS) "ok" else "refused"}")
        }.onFailure { AppLog.w(TAG, "could not schedule the job", it) }
    }

    fun cancel(context: Context) {
        runCatching { context.getSystemService(JobScheduler::class.java)?.cancel(JOB_ID) }
    }

    fun isScheduled(context: Context): Boolean =
        runCatching { context.getSystemService(JobScheduler::class.java)?.getPendingJob(JOB_ID) != null }.getOrDefault(false)

    /** [Store] in SharedPreferences (the core's process only writes and reads it). */
    class Prefs(context: Context) : Store {
        private val prefs = context.applicationContext.getSharedPreferences("pinohub-recovery", Context.MODE_PRIVATE)

        override var attempts: Int
            get() = prefs.getInt("attempts", 0)
            set(v) = prefs.edit().putInt("attempts", v).apply()
        override var lastRunAt: Long
            get() = prefs.getLong("last_run_at", 0)
            set(v) = prefs.edit().putLong("last_run_at", v).apply()
        override var lastRun: String
            get() = prefs.getString("last_run", "") ?: ""
            set(v) = prefs.edit().putString("last_run", v).apply()
        override var lastStartAt: Long
            get() = prefs.getLong("last_start_at", 0)
            set(v) = prefs.edit().putLong("last_start_at", v).apply()
    }
}
