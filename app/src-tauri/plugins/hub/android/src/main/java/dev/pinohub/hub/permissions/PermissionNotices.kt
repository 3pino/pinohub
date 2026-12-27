package dev.pinohub.hub.permissions

import android.app.ActivityManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.net.Uri
import android.os.Bundle
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import dev.pinohub.hub.installer.Catalog
import dev.pinohub.hub.link.Link
import dev.threepino.shizuku.PermissionWatch
import dev.threepino.shizuku.PermissionWatch.Watched
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The notices of missing permissions (development/permissions.md): one per app, for Pinohub's own settings and for
 * the catalog's apps that say what they need (tauri-kit's PermissionProvider). A setting is told once while it is
 * missing, nothing is told while the app is in front, and the notice goes when nothing is missing.
 */
object PermissionNotices {
    private const val TAG = "PermissionNotices"
    private const val CHANNEL = "pinohub-permissions"
    private const val PREFS = "pinohub-permissions"

    /** Recovery's job is 0x706e. */
    private const val JOB_ID = 0x7070
    private const val PERIOD_MS = 15 * 60 * 1000L

    /** A started app answers well within this; one that does not is asked again at the next check. */
    private const val ANSWER_SECONDS = 15L

    private val worker = Executors.newSingleThreadExecutor { r -> Thread(r, "pinohub-permissions").apply { isDaemon = true } }
    private val calls = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-permission-ask").apply { isDaemon = true } }
    private val waiting = AtomicBoolean()

    enum class Action { NONE, POST, UPDATE, CANCEL }

    /** What to do with an app's notice, and the settings told by it from now on. */
    data class Decision(val action: Action, val told: Set<String>)

    fun decide(missing: Set<String>, told: Set<String>, front: Boolean, showing: Boolean): Decision {
        // What was given is told again when it goes missing again
        val kept = told intersect missing
        return when {
            !front && !told.containsAll(missing) -> Decision(Action.POST, missing)
            showing && kept.isEmpty() -> Decision(Action.CANCEL, kept)
            // Some was given: the notice says what is left, without sounding again
            showing && kept != told -> Decision(Action.UPDATE, kept)
            else -> Decision(Action.NONE, kept)
        }
    }

    /** Looks at every app soon, on another thread; calls made while one waits are one. [done] runs after it. */
    fun check(context: Context, done: () -> Unit = {}) {
        val ctx = context.applicationContext
        if (!waiting.compareAndSet(false, true)) {
            worker.execute(done)
            return
        }
        worker.execute {
            waiting.set(false)
            for (entry in Catalog.ENTRIES) {
                runCatching { if (entry.pkg == ctx.packageName) own(ctx, entry) else other(ctx, entry) }
                    .onFailure { AppLog.w(TAG, "${entry.id}: ${it.javaClass.simpleName}", change = true) }
            }
            done()
        }
    }

    /** Every 15 minutes, also while the service does not run; the system keeps it across reboots. */
    fun schedule(context: Context) {
        runCatching {
            val scheduler = context.getSystemService(JobScheduler::class.java) ?: return
            if (scheduler.getPendingJob(JOB_ID)?.intervalMillis == PERIOD_MS) return
            val job = JobInfo.Builder(JOB_ID, ComponentName(context, PermissionJob::class.java))
                .setPeriodic(PERIOD_MS)
                .setPersisted(true)
                .build()
            scheduler.schedule(job)
        }.onFailure { AppLog.w(TAG, "could not schedule the job", it) }
    }

    private fun own(ctx: Context, entry: Catalog.Entry) {
        tell(ctx, entry, PermissionWatch.missing(ctx, PermissionNeeds.items(ctx)), front = ownScreenInFront(ctx))
    }

    private fun other(ctx: Context, entry: Catalog.Entry) {
        val pm = ctx.packageManager
        val info = runCatching { pm.getApplicationInfo(entry.pkg, 0) }.getOrNull() ?: return forget(ctx, entry)
        // Stopped by the user, or never opened: asking would start it again
        if (info.flags and ApplicationInfo.FLAG_STOPPED != 0) return
        if (Link.trusted(ctx, entry.pkg) == null) return forget(ctx, entry)
        val authority = PermissionWatch.authority(entry.pkg)
        // A version without the provider cannot say
        if (pm.resolveContentProvider(authority, 0)?.packageName != entry.pkg) return
        val answer = ask(ctx, authority) ?: return
        tell(
            ctx,
            entry,
            PermissionWatch.decode(answer.getString(PermissionWatch.KEY_ITEMS)),
            answer.getBoolean(PermissionWatch.KEY_FRONT),
        )
    }

    /** Starts the app's process when it does not run; it goes again like any process in the background. */
    private fun ask(ctx: Context, authority: String): Bundle? {
        val answer = calls.submit<Bundle?> {
            ctx.contentResolver.call(Uri.parse("content://$authority"), PermissionWatch.METHOD_MISSING, null, null)
        }
        return try {
            answer.get(ANSWER_SECONDS, TimeUnit.SECONDS)
        } catch (t: Throwable) {
            answer.cancel(true)
            AppLog.w(TAG, "no answer from $authority (${t.javaClass.simpleName})", change = true)
            null
        }
    }

    private fun tell(ctx: Context, entry: Catalog.Entry, missing: List<Watched>, front: Boolean) {
        val nm = ctx.getSystemService(NotificationManager::class.java)
        val tag = noticeTag(entry.pkg)
        val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val told = prefs.getStringSet(entry.pkg, emptySet()).orEmpty()
        val showing = nm.activeNotifications.any { it.tag == tag }
        val decision = decide(missing.map { it.id }.toSet(), told, front, showing)
        var next = decision.told
        when (decision.action) {
            Action.CANCEL -> nm.cancel(tag, 0)
            // Without the permission to notify, nothing was told: it is once the permission is there
            Action.POST -> if (nm.areNotificationsEnabled()) {
                nm.notify(tag, 0, notice(ctx, nm, entry, missing, again = true))
                AppLog.i(TAG, "${entry.id}: told ${next.joinToString()}")
            } else {
                next = told intersect missing.map { it.id }.toSet()
            }
            Action.UPDATE -> nm.notify(tag, 0, notice(ctx, nm, entry, missing.filter { it.id in next }, again = false))
            Action.NONE -> Unit
        }
        if (next != told) prefs.edit().putStringSet(entry.pkg, next).apply()
    }

    private fun forget(ctx: Context, entry: Catalog.Entry) {
        ctx.getSystemService(NotificationManager::class.java).cancel(noticeTag(entry.pkg), 0)
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().remove(entry.pkg).apply()
    }

    private fun noticeTag(pkg: String) = "permissions:$pkg"

    private fun notice(
        ctx: Context,
        nm: NotificationManager,
        entry: Catalog.Entry,
        missing: List<Watched>,
        again: Boolean,
    ): Notification {
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL, ctx.getString(R.string.pinohub_channel_permissions), NotificationManager.IMPORTANCE_DEFAULT),
        )
        val title = ctx.getString(R.string.pinohub_permissions_title, entry.name)
        val text = missing.joinToString("・") { it.name }
        val builder = Notification.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.pinohub_ic_stat)
            .setContentTitle(title)
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setOnlyAlertOnce(!again)
            .setAutoCancel(true)
        // The app opens on the row that fixes it (tauri-kit's take_open_request; Pinohub's take_permission_request)
        ctx.packageManager.getLaunchIntentForPackage(entry.pkg)?.let { intent ->
            intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            intent.putExtra(PermissionWatch.EXTRA_OPEN, true)
            builder.setContentIntent(
                PendingIntent.getActivity(
                    ctx,
                    entry.pkg.hashCode(),
                    intent,
                    PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                ),
            )
        }
        return builder.build()
    }

    /** Pinohub's screen is its own process (`:ui`): in front while that process is. */
    private fun ownScreenInFront(ctx: Context): Boolean {
        val am = ctx.getSystemService(ActivityManager::class.java) ?: return false
        return am.runningAppProcesses.orEmpty().any {
            it.processName == "${ctx.packageName}:ui" &&
                it.importance <= ActivityManager.RunningAppProcessInfo.IMPORTANCE_VISIBLE
        }
    }
}
