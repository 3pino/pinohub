package dev.pinohub.hub.copy

import android.app.AppOpsManager
import android.app.usage.UsageEvents
import android.app.usage.UsageStatsManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.provider.Settings
import android.view.inputmethod.InputMethodManager
import dev.pinohub.hub.AppLog

/**
 * The copy button's pause, as Offsave's (its development/design/overview.md, "決済アプリのための一時停止"): while an
 * app of Offsave's list ([PauseApps]) is in front, Pinohub takes its own accessibility service out of
 * `enabled_accessibility_services`, and puts it back once the app is left (another app in front, the screen
 * off, 30 minutes). While it is out, the app in front is read from the usage stats. A process that starts
 * again in the middle of a pause goes on with it ([resume]).
 *
 * Offsave changes the same setting for the same apps at about the same time. Each takes out and puts back only
 * its own entry, but two writes at once could undo one of them: Pinohub writes a little later than Offsave does
 * ([BEGIN_DELAY_MS], [END_DELAY_MS]) and looks again after each write.
 *
 * Needs WRITE_SECURE_SETTINGS and the usage access (both given through Shizuku when the button is turned on).
 */
object CopyPause {
    private const val TAG = "CopyPause"
    private const val ENABLED = "enabled_accessibility_services"
    private const val ENABLED_FLAG = "accessibility_enabled"
    private const val TICK_MS = 700L
    private const val BEGIN_DELAY_MS = 300L
    private const val END_DELAY_MS = 1_500L
    private const val VERIFY_MS = 1_000L

    /** Not counted as in front: a permission dialog or the system's UI over the paused app does not end the pause. */
    private val IGNORED = setOf(
        "com.android.systemui",
        "android",
        "com.google.android.permissioncontroller",
        "com.android.permissioncontroller",
    )

    private val main = Handler(Looper.getMainLooper())
    private var fg: String? = null
    private var unknownSince = 0L
    private var lastQuery = 0L
    private var appContext: Context? = null

    private val serviceClass: String = CopyService::class.java.name

    fun canWriteSecure(ctx: Context): Boolean =
        ctx.checkSelfPermission("android.permission.WRITE_SECURE_SETTINGS") == PackageManager.PERMISSION_GRANTED

    @Suppress("DEPRECATION")
    fun hasUsageAccess(ctx: Context): Boolean {
        val ops = ctx.getSystemService(Context.APP_OPS_SERVICE) as AppOpsManager
        val mode = if (Build.VERSION.SDK_INT >= 29) {
            ops.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), ctx.packageName)
        } else {
            ops.checkOpNoThrow(AppOpsManager.OPSTR_GET_USAGE_STATS, Process.myUid(), ctx.packageName)
        }
        return mode == AppOpsManager.MODE_ALLOWED
    }

    fun ready(ctx: Context): Boolean = canWriteSecure(ctx) && hasUsageAccess(ctx)

    /** The app paused for now (null: not paused). */
    fun active(ctx: Context): String? = CopySettings(ctx).pausePackage

    /** Whether the service is in the system's list now. */
    fun serviceListed(ctx: Context): Boolean = runCatching {
        ServiceList.contains(Settings.Secure.getString(ctx.contentResolver, ENABLED), ctx.packageName, serviceClass)
    }.getOrDefault(false)

    /** An app came to the front (the service's window events). One of the list: the service goes out. */
    fun onForeground(ctx: Context, pkg: String) {
        val app = ctx.applicationContext
        main.post {
            if (active(app) != null || pkg !in PauseApps.packages(app) || !ready(app)) return@post
            begin(app, pkg)
        }
    }

    private fun begin(ctx: Context, pkg: String) {
        val s = CopySettings(ctx)
        s.pausePackage = pkg
        s.pauseStartedAt = System.currentTimeMillis()
        AppLog.i(TAG, "paused for $pkg")
        main.postDelayed({ if (active(ctx) != null) take(ctx) }, BEGIN_DELAY_MS)
        startLoop(ctx)
    }

    private fun take(ctx: Context) {
        write(ctx) { ServiceList.without(it, ctx.packageName, serviceClass) }
        main.postDelayed({
            if (active(ctx) != null && serviceListed(ctx)) write(ctx) { ServiceList.without(it, ctx.packageName, serviceClass) }
        }, VERIFY_MS)
    }

    /** A process that starts in the middle of a pause goes on with it (or ends it, when it cannot go on). */
    fun resume(ctx: Context) {
        val app = ctx.applicationContext
        main.post {
            if (active(app) == null) return@post
            if (!ready(app)) end(app) else startLoop(app)
        }
    }

    /** The button was turned off: the pause is forgotten, and the service is not put back. */
    fun forget(ctx: Context) {
        val app = ctx.applicationContext
        main.post {
            main.removeCallbacks(tick)
            CopySettings(app).pausePackage = null
        }
    }

    private fun startLoop(ctx: Context) {
        appContext = ctx
        main.removeCallbacks(tick)
        fg = active(ctx)
        unknownSince = 0
        lastQuery = CopySettings(ctx).pauseStartedAt
        main.postDelayed(tick, TICK_MS)
    }

    private val tick = Runnable { tickNow() }

    private fun tickNow() {
        val ctx = appContext ?: return
        val current = active(ctx) ?: return
        val now = System.currentTimeMillis()
        readForeground(ctx, now)
        val power = ctx.getSystemService(Context.POWER_SERVICE) as PowerManager
        val step = PausePlan.next(
            fg = fg,
            current = current,
            pausePackages = PauseApps.packages(ctx),
            ignored = IGNORED + keyboards(ctx),
            screenOn = power.isInteractive,
            elapsedMs = now - CopySettings(ctx).pauseStartedAt,
            unknownMs = if (fg == null && unknownSince > 0) now - unknownSince else 0,
        )
        when (step) {
            is PausePlan.Step.End -> end(ctx)
            is PausePlan.Step.Keep -> {
                if (step.pkg != current) CopySettings(ctx).pausePackage = step.pkg
                main.postDelayed(tick, TICK_MS)
            }
        }
    }

    private fun keyboards(ctx: Context): Set<String> = runCatching {
        ctx.getSystemService(InputMethodManager::class.java).enabledInputMethodList.map { it.packageName }.toSet()
    }.getOrDefault(emptySet())

    /** The app in front, from the usage stats' events since the last look. */
    private fun readForeground(ctx: Context, now: Long) {
        val usm = ctx.getSystemService(Context.USAGE_STATS_SERVICE) as UsageStatsManager
        try {
            // A little overlap (the events can come late), but nothing from before the pause began
            val startedAt = CopySettings(ctx).pauseStartedAt
            val events = usm.queryEvents(maxOf(startedAt, lastQuery - 500), now)
            val e = UsageEvents.Event()
            while (events.hasNextEvent()) {
                events.getNextEvent(e)
                if (e.timeStamp < startedAt) continue
                when (e.eventType) {
                    @Suppress("DEPRECATION") UsageEvents.Event.MOVE_TO_FOREGROUND -> fg = e.packageName
                    @Suppress("DEPRECATION") UsageEvents.Event.MOVE_TO_BACKGROUND -> if (fg == e.packageName) fg = null
                }
            }
            lastQuery = now
        } catch (t: Exception) {
            AppLog.w(TAG, "the app in front cannot be read", t)
        }
        if (fg == null && unknownSince == 0L) unknownSince = now
        if (fg != null) unknownSince = 0
    }

    /** Ends the pause: the service comes back a little later (after Offsave's own), when the button is still on. */
    private fun end(ctx: Context) {
        main.removeCallbacks(tick)
        val s = CopySettings(ctx)
        val pkg = s.pausePackage ?: return
        s.pausePackage = null
        AppLog.i(TAG, "pause for $pkg ended")
        main.postDelayed({ putBack(ctx) }, END_DELAY_MS)
    }

    private fun putBack(ctx: Context) {
        if (active(ctx) != null || !CopySettings(ctx).wanted) return
        if (!canWriteSecure(ctx)) {
            AppLog.w(TAG, "cannot put the service back: no WRITE_SECURE_SETTINGS")
            return
        }
        write(ctx) { ServiceList.with(it, ctx.packageName, serviceClass) }
        runCatching { Settings.Secure.putInt(ctx.contentResolver, ENABLED_FLAG, 1) }
        main.postDelayed({
            if (active(ctx) == null && CopySettings(ctx).wanted && !serviceListed(ctx)) {
                write(ctx) { ServiceList.with(it, ctx.packageName, serviceClass) }
            }
        }, VERIFY_MS)
    }

    /** Changes the list: [change] gets the value now and gives the new one (null removes the setting). */
    fun write(ctx: Context, change: (String?) -> String?): Boolean = try {
        val cr = ctx.contentResolver
        Settings.Secure.putString(cr, ENABLED, change(Settings.Secure.getString(cr, ENABLED)))
        true
    } catch (t: Exception) {
        AppLog.w(TAG, "the accessibility services cannot be written", t)
        false
    }
}
