package dev.pinohub.hub

import android.app.Application
import android.content.Context
import android.net.ConnectivityManager
import android.os.Build
import dev.pinohub.hub.data.DataFolder
import dev.pinohub.hub.data.SharedCopy
import dev.pinohub.hub.diag.DiagReport
import dev.pinohub.hub.installer.Installer
import dev.pinohub.hub.permissions.PermissionNotices
import dev.pinohub.hub.sync.SyncCore
import java.io.File

/**
 * Process-wide state of the hub. The plugin lives in a library, so there is no Application
 * class of our own: whoever runs first (the plugin, the service, the boot receiver) calls [init].
 *
 * Pinohub runs in up to three processes (development/tunnel.md, "プロセス"): the app's own process is the core
 * (the service, the server connection, the providers and receivers), the screen (Tauri's
 * WebView and Rust) has a process of its own, `:ui`, that Android may end once it is closed, and
 * Pinohub Sync's engine has one, `:sync`, while there is a sync folder ([dev.pinohub.hub.sync.SyncEngine]).
 * The screen reaches the core only through [dev.pinohub.hub.core.CoreProvider].
 */
object Hub {
    @Volatile
    private var ctx: Context? = null

    val context: Context
        get() = ctx ?: error("Hub.init has not run")

    @Synchronized
    fun init(context: Context) {
        if (ctx != null) return
        val app = context.applicationContext
        ctx = app
        val role = when {
            isCore(app) -> "core"
            processName.endsWith(":sync") -> "sync"
            else -> "ui"
        }
        AppLog.init(app, role, versionName())
        if (isCore(app)) {
            // Before anything is written: the secrets are masked in the core's lines
            AppLog.mask = { DiagReport.mask(app, it) }
            // The log of the versions before this one (now in the shared diagnostic log's folder)
            runCatching { File(app.filesDir, "hub.log").delete() }
            runCatching { File(app.filesDir, "hub.log.1").delete() }
            // No install runs yet: the APKs still here are left over
            runCatching { Installer.clearLeftovers(app.noBackupFilesDir, app.getExternalFilesDir(null)) }
            // The settings and the node's state move to the unified folder before anything of the core reads them
            // (a ContentProvider runs this first in the core's process, before the service and the receivers)
            runCatching { DataFolder.start(app) }
                .onFailure { AppLog.e("Hub", "the data folder is not ready", it, change = true) }
        }
        // tauri-kit's Shizuku library writes its warnings to pinohub's log
        dev.threepino.shizuku.ShizukuShell.warn = { msg, t -> AppLog.w("ShizukuShell", msg, t) }
        // Why the core's process before this one ended (once per exit), beside the service's own lines
        if (isCore(app)) {
            runCatching { dev.pinohub.hub.tunnel.ExitReasons.logNew(app) }
            dev.pinohub.hub.tunnel.ExitTrace.install()
            // The recovery job is cancelled by an update or a force stop: put it back while the service is wanted
            runCatching {
                if (dev.pinohub.hub.tunnel.TunnelSettings(app).wantRunning) dev.pinohub.hub.tunnel.Recovery.schedule(app)
            }
            runCatching { dev.pinohub.hub.copy.CopyFeature.init(app) }
                .onFailure { AppLog.w("CopyFeature", "could not observe Shizuku", it) }
            // What was changed in the shared copy of the settings while the core was not running
            SharedCopy.sync(app)
            // Permissions taken away while the core was not running (Android ends the process for some of them)
            PermissionNotices.schedule(app)
            PermissionNotices.check(app)
            // Pinohub Sync, when this device has sync folders
            runCatching { SyncCore.resume(app) }.onFailure { AppLog.w("Sync", "could not start", it) }
        }
    }

    /** This process's name: the package for the core, `<package>:ui` for the screen. */
    val processName: String by lazy {
        if (Build.VERSION.SDK_INT >= 28) {
            Application.getProcessName()
        } else {
            runCatching { File("/proc/self/cmdline").readText().substringBefore('\u0000').trim() }.getOrDefault("")
        }
    }

    /** Whether this is the core's process (the app's own, where the service runs). */
    fun isCore(context: Context): Boolean = processName.isEmpty() || processName == context.packageName

    val connectivity: ConnectivityManager by lazy {
        context.getSystemService(ConnectivityManager::class.java)
    }

    /** The app's launcher activity (the notification opens the app with it). */
    fun launchIntent() = context.packageManager.getLaunchIntentForPackage(context.packageName)

    fun versionName(): String = runCatching {
        context.packageManager.getPackageInfo(context.packageName, 0).versionName ?: "?"
    }.getOrDefault("?")
}
