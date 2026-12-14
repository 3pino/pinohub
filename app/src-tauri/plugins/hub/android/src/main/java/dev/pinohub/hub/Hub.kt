package dev.pinohub.hub

import android.content.Context
import android.net.ConnectivityManager

/**
 * Process-wide state of the hub. The plugin lives in a library, so there is no Application
 * class of our own: whoever runs first (the plugin, the service, the boot receiver) calls [init].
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
        AppLog.init(app.filesDir)
        // Why the process before this one ended (once per exit), beside the service's own lines
        runCatching { dev.pinohub.hub.tunnel.ExitReasons.logNew(app) }
    }

    val connectivity: ConnectivityManager by lazy {
        context.getSystemService(ConnectivityManager::class.java)
    }

    /** The app's launcher activity (the notification opens the app with it). */
    fun launchIntent() = context.packageManager.getLaunchIntentForPackage(context.packageName)

    fun versionName(): String = runCatching {
        context.packageManager.getPackageInfo(context.packageName, 0).versionName ?: "?"
    }.getOrDefault("?")
}
