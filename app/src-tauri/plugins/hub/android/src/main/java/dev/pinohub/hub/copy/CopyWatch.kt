package dev.pinohub.hub.copy

import android.app.Activity
import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R
import dev.pinohub.hub.copy.CopyRules.ForegroundAction
import dev.pinohub.hub.copy.CopyRules.NoticeKind
import dev.pinohub.hub.copy.CopyRules.WatchState
import dev.pinohub.hub.push.Messages

/**
 * Notices a copy in any app (development/push.md, "Android でコピーしたもの"). Android does not tell an app in the
 * background that the clipboard changed; it skips the app's listener and writes so to the system's log. So the core's
 * process keeps a listener and reads `logcat` directly using the app's own `READ_LOGS` permission (granted once
 * through Shizuku, persisted across reboots). When a change is detected, [CopyReader] briefly focuses an invisible
 * overlay window to read the clipboard and sends it automatically.
 *
 * On Android 13+, LogcatManagerService prompts only while the app is in the foreground (PROCESS_STATE_TOP), caches
 * allow/deny for 60 s for new readers, and silently restricts a denied reader to the app's own UID without closing
 * the stream. So a short probe runs first to confirm cross-UID access (and trigger the prompt once), then the
 * long-running stream opens inside the 60 s window and stays open while the core process lives. Pressing resume during
 * the 60 s cached denial enters [WatchState.STARTING] without reopening `logcat`, waits for the deadline while the
 * app stays in the foreground with the screen on, and pauses until the user returns if they leave the screen. On
 * denial or unexpected end, it posts a silent notification in the Pinohub Clip channel instead of retrying in the
 * background.
 */
object CopyWatch {
    private const val TAG = "CopyWatch"
    private const val OLD_CHANNEL_COPY = "pinohub-copy"
    private const val NOTIFICATION_TAG = "pinohub-copy-status"
    private const val NOTIFICATION_GROUP = "pinohub-copy-status"
    private const val NOTIFICATION_ID = 4001
    private const val REQUEST_SETTINGS = 1
    private const val REQUEST_LAUNCH = 2

    private val main = Handler(Looper.getMainLooper())
    private val listener = ClipboardManager.OnPrimaryClipChangedListener {}

    @Volatile var state: WatchState = WatchState.OFF
        private set
    @Volatile var deniedAtMs: Long? = null
        private set
    @Volatile var retryPending: Boolean = false
        private set
    @Volatile private var openSettingsRequested = false
    @Volatile private var running = false
    @Volatile private var sessionId = 0L
    @Volatile private var activeProcess: java.lang.Process? = null
    @Volatile private var listenerRegistered = false
    @Volatile private var ownAtMs: Long? = null
    @Volatile private var appContext: Context? = null
    private var thread: Thread? = null

    private val readLater = Runnable {
        val app = appContext ?: return@Runnable
        if (!running || CopyRules.isWithinOwnCopy(SystemClock.elapsedRealtime(), ownAtMs)) return@Runnable
        CopyReader.captureAndSend(app)
    }

    private val retryLater = Runnable {
        val app = appContext ?: return@Runnable
        synchronized(this) {
            if (!retryPending || running) return@synchronized
            val wanted = CopySettings(app).wanted
            val hasPermissions = CopyFeature.hasOverlay(app) && CopyFeature.hasReadLogs(app)
            if (!wanted) {
                stopLocked(app, WatchState.OFF)
                return@synchronized
            }
            if (!hasPermissions) {
                stopLocked(app, WatchState.NO_PERMISSION)
                postNotice(app, WatchState.NO_PERMISSION)
                return@synchronized
            }
            val now = SystemClock.elapsedRealtime()
            val remaining = CopyRules.denyCooldownRemainingMs(state, Build.VERSION.SDK_INT, now, deniedAtMs, retryPending = true)
            if (remaining > 0L) {
                // Handler.postDelayed uses uptimeMillis, which can fall behind elapsedRealtime during deep sleep.
                if (isAppInForeground(app) && isScreenInteractive(app)) {
                    scheduleRetryLocked(remaining)
                } else {
                    pauseRetryLocked(app)
                }
                return@synchronized
            }
            if (!isAppInForeground(app) || !isScreenInteractive(app)) {
                pauseRetryLocked(app)
                return@synchronized
            }
            retryPending = false
            launchLocked(app)
        }
    }

    /** Removes the retired `pinohub-copy` notification channel (and any leftover notification on it). */
    fun deleteOldChannel(ctx: Context) {
        runCatching {
            ctx.applicationContext.getSystemService(NotificationManager::class.java).deleteNotificationChannel(OLD_CHANNEL_COPY)
        }
    }

    fun requestOpenSettings() {
        openSettingsRequested = true
    }

    fun takeOpenSettingsRequest(): Boolean {
        val requested = openSettingsRequested
        openSettingsRequested = false
        return requested
    }

    /** Pinohub puts text on the clipboard (e.g. from another device): ignore briefly and never echo it back. */
    fun ownText(text: String) {
        ownAtMs = SystemClock.elapsedRealtime()
        main.removeCallbacks(readLater)
        CopyReader.markOwn(CopyRules.clipSignature(text, null))
    }

    /** Pinohub puts a file/image URI on the clipboard: ignore briefly and never echo it back. */
    fun ownUri(uri: String) {
        ownAtMs = SystemClock.elapsedRealtime()
        main.removeCallbacks(readLater)
        CopyReader.markOwn(CopyRules.uriSignature(uri))
    }

    /** Called when the core process starts: runs immediately on Android 12-, or waits for foreground on Android 13+. */
    @Synchronized
    fun onResumeProcess(ctx: Context, wanted: Boolean, hasOverlay: Boolean, hasReadLogs: Boolean) {
        val next = CopyRules.statusOnResume(wanted, hasOverlay, hasReadLogs, Build.VERSION.SDK_INT)
        when (next) {
            WatchState.OFF -> {
                state = WatchState.OFF
                cancelNotice(ctx)
            }
            WatchState.NO_PERMISSION -> {
                state = WatchState.NO_PERMISSION
                if (!isAppInForeground(ctx)) postNotice(ctx, WatchState.NO_PERMISSION)
            }
            WatchState.STARTING -> launchLocked(ctx)
            WatchState.NEEDS_OPEN -> {
                if (state == WatchState.OFF || state == WatchState.NO_PERMISSION) {
                    state = WatchState.NEEDS_OPEN
                    if (!isAppInForeground(ctx)) postNotice(ctx, WatchState.NEEDS_OPEN)
                }
            }
            else -> Unit
        }
    }

    /** Called when the app is open in the foreground or the user presses resume; never reopens an active stream. */
    @Synchronized
    fun startFromForeground(ctx: Context, wanted: Boolean, hasOverlay: Boolean, hasReadLogs: Boolean, manual: Boolean = false) {
        if (!wanted) {
            stopLocked(ctx, WatchState.OFF)
            return
        }
        if (!hasOverlay || !hasReadLogs) {
            stopLocked(ctx, WatchState.NO_PERMISSION)
            postNotice(ctx, WatchState.NO_PERMISSION)
            return
        }
        val now = SystemClock.elapsedRealtime()
        when (CopyRules.foregroundAction(wanted, true, state, Build.VERSION.SDK_INT, now, deniedAtMs, retryPending, manual)) {
            ForegroundAction.IGNORE -> return
            ForegroundAction.WAIT_COOLDOWN -> {
                val remaining = CopyRules.denyCooldownRemainingMs(state, Build.VERSION.SDK_INT, now, deniedAtMs, retryPending = true)
                if (remaining > 0L) {
                    appContext = ctx.applicationContext
                    retryPending = true
                    state = WatchState.STARTING
                    scheduleRetryLocked(remaining)
                    AppLog.i(TAG, "waiting for denial cooldown (${remaining}ms)")
                    return
                }
                retryPending = false
                launchLocked(ctx)
            }
            ForegroundAction.START_NOW -> {
                retryPending = false
                launchLocked(ctx)
            }
        }
    }

    /** Pauses a queued denial-cooldown retry when the user leaves the screen. */
    @Synchronized
    fun pauseRetry(ctx: Context) {
        if (!retryPending) return
        pauseRetryLocked(ctx.applicationContext)
    }

    @Synchronized
    fun stop(ctx: Context, nextState: WatchState = WatchState.OFF) {
        stopLocked(ctx, nextState)
    }

    fun notifyNeedsOpen(ctx: Context) {
        postNotice(ctx, WatchState.NEEDS_OPEN)
    }

    fun cancelNotice(ctx: Context) {
        runCatching {
            ctx.applicationContext.getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_TAG, NOTIFICATION_ID)
        }
    }

    private fun scheduleRetryLocked(delayMs: Long) {
        main.removeCallbacks(retryLater)
        main.postDelayed(retryLater, delayMs)
    }

    private fun pauseRetryLocked(ctx: Context) {
        main.removeCallbacks(retryLater)
        if (state == WatchState.STARTING && !running) {
            state = WatchState.NEEDS_OPEN
            postNotice(ctx, WatchState.NEEDS_OPEN)
        }
    }

    private fun stopLocked(ctx: Context, nextState: WatchState) {
        val wasActive = running || retryPending || state == WatchState.STARTING || state == WatchState.RUNNING
        running = false
        retryPending = false
        main.removeCallbacks(retryLater)
        sessionId++
        state = nextState
        if (nextState == WatchState.OFF) {
            deniedAtMs = null
            CopyReader.reset()
        }
        main.removeCallbacks(readLater)
        CopyReader.cancel()
        removeListener(ctx.applicationContext)
        runCatching { activeProcess?.destroy() }
        activeProcess = null
        thread?.interrupt()
        thread = null
        if (nextState == WatchState.OFF) cancelNotice(ctx)
        if (wasActive) AppLog.i(TAG, "stopped ($nextState)")
    }

    private fun launchLocked(ctx: Context) {
        val app = ctx.applicationContext
        appContext = app
        retryPending = false
        main.removeCallbacks(retryLater)
        running = true
        val mySession = ++sessionId
        state = WatchState.STARTING
        thread = Thread({ runSession(app, mySession) }, "pinohub-copy-watch").apply {
            isDaemon = true
            start()
        }
        AppLog.i(TAG, "starting probe")
    }

    private fun runSession(ctx: Context, mySession: Long) {
        val probe = probe(ctx, mySession)
        if (!isCurrent(mySession)) return
        if (probe != WatchState.RUNNING) {
            finishSession(ctx, mySession, probe)
            return
        }
        val ended = readStream(ctx, mySession)
        if (!isCurrent(mySession)) return
        finishSession(ctx, mySession, ended)
    }

    /** Probes whether logd grants cross-UID access (and triggers the Android 13+ prompt while in the foreground). */
    private fun probe(ctx: Context, mySession: Long): WatchState {
        return try {
            val myUid = Process.myUid()
            val p = ProcessBuilder(*CopyRules.probeArgs()).redirectErrorStream(true).start()
            synchronized(this) {
                if (!isCurrent(mySession)) {
                    runCatching { p.destroy() }
                    return WatchState.OFF
                }
                activeProcess = p
            }
            var sawOtherUid = false
            try {
                runCatching { p.outputStream.close() }
                p.inputStream.bufferedReader().useLines { lines ->
                    for (line in lines) {
                        if (!isCurrent(mySession)) break
                        if (!sawOtherUid && CopyRules.hasOtherUidLog(line, myUid)) {
                            sawOtherUid = true
                        }
                    }
                }
                val exit = p.waitFor()
                val result = CopyRules.resolveProbe(exit, sawOtherUid)
                if (result != WatchState.RUNNING) {
                    AppLog.w(TAG, "logcat probe ended as $result (exit=$exit, sawOtherUid=$sawOtherUid)")
                }
                result
            } finally {
                runCatching { p.destroy() }
                synchronized(this) {
                    if (activeProcess === p) activeProcess = null
                }
            }
        } catch (t: Throwable) {
            if (isCurrent(mySession)) AppLog.w(TAG, "logcat probe failed: ${t.message ?: t.javaClass.simpleName}")
            WatchState.STOPPED
        }
    }

    /** Opens the long-running ClipboardService logcat stream until it ends or [stop] is called. */
    private fun readStream(ctx: Context, mySession: Long): WatchState {
        // The listener must be registered for Android to emit the denial line while Pinohub is in the background
        addListener(ctx)
        val args = CopyRules.logcatArgs(CopyRules.logcatSince(System.currentTimeMillis()), Build.VERSION.SDK_INT)
        return try {
            val p = ProcessBuilder(*args).redirectErrorStream(true).start()
            synchronized(this) {
                if (!isCurrent(mySession)) {
                    runCatching { p.destroy() }
                    return WatchState.OFF
                }
                activeProcess = p
                state = WatchState.RUNNING
                deniedAtMs = null
                retryPending = false
            }
            cancelNotice(ctx)
            AppLog.i(TAG, "reading logcat (${CopyRules.logcatFilter(Build.VERSION.SDK_INT)})")
            try {
                runCatching { p.outputStream.close() }
                p.inputStream.bufferedReader().useLines { lines ->
                    for (line in lines) {
                        if (!isCurrent(mySession)) break
                        if (CopyRules.isClipChange(line, ctx.packageName)) changed(ctx)
                    }
                }
                if (isCurrent(mySession)) {
                    val exit = runCatching { p.waitFor() }.getOrDefault(-1)
                    AppLog.w(TAG, "logcat stream ended (exit=$exit)")
                }
            } finally {
                runCatching { p.destroy() }
                synchronized(this) {
                    if (activeProcess === p) activeProcess = null
                }
            }
            WatchState.STOPPED
        } catch (t: Throwable) {
            if (isCurrent(mySession)) AppLog.w(TAG, "logcat stream failed: ${t.message ?: t.javaClass.simpleName}")
            WatchState.STOPPED
        }
    }

    private fun finishSession(ctx: Context, mySession: Long, nextState: WatchState) {
        val shouldNotify = synchronized(this) {
            if (!isCurrent(mySession)) return@synchronized false
            running = false
            retryPending = false
            state = nextState
            if (nextState == WatchState.DENIED) {
                deniedAtMs = SystemClock.elapsedRealtime()
            }
            thread = null
            true
        }
        if (!shouldNotify) return
        main.removeCallbacks(readLater)
        CopyReader.cancel()
        removeListener(ctx)
        postNotice(ctx, nextState)
    }

    private fun isCurrent(mySession: Long): Boolean = running && sessionId == mySession

    private fun addListener(ctx: Context) {
        if (listenerRegistered) return
        listenerRegistered = true
        main.post {
            runCatching { ctx.getSystemService(ClipboardManager::class.java).addPrimaryClipChangedListener(listener) }
        }
    }

    private fun removeListener(ctx: Context) {
        if (!listenerRegistered) return
        listenerRegistered = false
        main.post {
            runCatching { ctx.getSystemService(ClipboardManager::class.java).removePrimaryClipChangedListener(listener) }
        }
    }

    private fun changed(ctx: Context) {
        if (CopyRules.isWithinOwnCopy(SystemClock.elapsedRealtime(), ownAtMs)) return
        appContext = ctx.applicationContext
        main.removeCallbacks(readLater)
        main.postDelayed(readLater, CopyRules.READ_DEBOUNCE_MS)
    }

    private fun isAppInForeground(ctx: Context): Boolean = runCatching {
        val myUid = Process.myUid()
        val am = ctx.getSystemService(ActivityManager::class.java) ?: return false
        am.runningAppProcesses.orEmpty().any {
            it.uid == myUid && it.importance == ActivityManager.RunningAppProcessInfo.IMPORTANCE_FOREGROUND
        }
    }.getOrDefault(false)

    private fun isScreenInteractive(ctx: Context): Boolean = runCatching {
        ctx.getSystemService(PowerManager::class.java)?.isInteractive ?: true
    }.getOrDefault(true)

    private fun postNotice(ctx: Context, watchState: WatchState) {
        val kind = CopyRules.noticeKind(watchState)
        val textRes = when (kind) {
            NoticeKind.STOPPED -> R.string.pinohub_copy_stopped
            NoticeKind.NO_PERMISSION -> R.string.pinohub_copy_no_permission
            NoticeKind.NONE -> return
        }
        val app = ctx.applicationContext
        runCatching {
            val nm = Messages.ensureChannel(app)
            val b = Notification.Builder(app, Messages.CHANNEL)
                .setSmallIcon(R.drawable.pinohub_ic_stat)
                .setContentTitle(app.getString(R.string.pinohub_channel_clips))
                .setContentText(app.getString(textRes))
                .setGroup(NOTIFICATION_GROUP)
                .setGroupAlertBehavior(Notification.GROUP_ALERT_SUMMARY)
                .setAutoCancel(true)
                .setOnlyAlertOnce(true)
            if (Build.VERSION.SDK_INT >= 29) {
                b.setSilent(true)
            }
            val tapIntent = if (kind == NoticeKind.NO_PERMISSION) {
                PendingIntent.getActivity(
                    app,
                    REQUEST_SETTINGS,
                    Intent(app, CopySettingsActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                )
            } else {
                Hub.launchIntent()?.let { launch ->
                    PendingIntent.getActivity(
                        app,
                        REQUEST_LAUNCH,
                        launch,
                        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                    )
                }
            }
            tapIntent?.let { b.setContentIntent(it) }
            nm.notify(NOTIFICATION_TAG, NOTIFICATION_ID, b.build())
        }.onFailure { AppLog.w(TAG, "notice not posted: ${it.message ?: it.javaClass.simpleName}") }
    }
}

/** What the missing-permission notification opens: Pinohub, selecting Settings where the toggle lives. */
class CopySettingsActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Hub.init(this)
        CopyWatch.requestOpenSettings()
        Hub.launchIntent()?.let { startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)) }
        finish()
    }
}
