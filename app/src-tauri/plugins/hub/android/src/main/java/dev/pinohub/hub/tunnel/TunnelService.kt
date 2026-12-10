package dev.pinohub.hub.tunnel

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.os.Build
import android.os.IBinder
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R
import io.nekohasekai.libbox.CommandServer
import io.nekohasekai.libbox.CommandServerHandler
import io.nekohasekai.libbox.Libbox
import io.nekohasekai.libbox.OverrideOptions
import io.nekohasekai.libbox.SetupOptions
import io.nekohasekai.libbox.SystemProxyStatus
import java.util.concurrent.Executors

enum class CoreState { Stopped, Starting, Running, Stopping }

/**
 * Foreground service that hosts the core: a local proxy on 127.0.0.1 and the tailnet node.
 * It holds no VPN slot, so it coexists with AdGuard (which is the VPN).
 */
class TunnelService : Service(), CommandServerHandler {

    private val worker = Executors.newSingleThreadExecutor()
    private var commandServer: CommandServer? = null

    override fun onCreate() {
        super.onCreate()
        Hub.init(this)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                TunnelSettings(this).wantRunning = false
                worker.execute { stopCore(); stopSelf() }
            }
            ACTION_RESTART -> {
                startForegroundCompat()
                worker.execute {
                    if (state != CoreState.Stopped) {
                        setState(CoreState.Stopping, "")
                        runCatching { stopCoreInner() }
                        setState(CoreState.Stopped, "")
                    }
                    startCore()
                }
            }
            else -> {
                // Must always call startForeground after startForegroundService().
                startForegroundCompat()
                if (state == CoreState.Stopped) {
                    worker.execute { startCore() }
                }
            }
        }
        return START_STICKY
    }

    override fun onDestroy() {
        worker.execute { stopCore() }
        super.onDestroy()
    }

    // --- core lifecycle (runs on the worker thread) ---------------------------------------

    private fun startCore() {
        setState(CoreState.Starting, "")
        AppLog.i(TAG, "starting core ${coreVersion()}")
        try {
            val paths = TunnelPaths(filesDir)
            ensureLibbox(paths)
            val options = TunnelSettings(this).options
            val config = ConfigBuilder.build(paths, options, Build.MODEL)
            // Keep the previous run's log for the report.
            if (paths.log.length() > 0) {
                paths.prevLog.delete()
                paths.log.renameTo(paths.prevLog)
            }

            DefaultNetworkMonitor.start {
                AppLog.i(TAG, "default interface switched: resetNetwork()")
                runCatching { commandServer?.resetNetwork() }
            }

            val cs = CommandServer(this, TunnelPlatform(applicationContext))
            cs.start()
            commandServer = cs
            cs.startOrReloadService(config, OverrideOptions())
            setState(CoreState.Running, "")
            AppLog.i(TAG, "core running")
            updateNotification()
        } catch (t: Throwable) {
            AppLog.e(TAG, "start failed", t)
            runCatching { stopCoreInner() }
            setState(CoreState.Stopped, t.message ?: t.javaClass.simpleName)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    private fun stopCore() {
        if (state == CoreState.Stopped) return
        setState(CoreState.Stopping, "")
        AppLog.i(TAG, "stopping core")
        runCatching { stopCoreInner() }.onFailure { AppLog.w(TAG, "stop failed", it) }
        setState(CoreState.Stopped, "")
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    private fun stopCoreInner() {
        runCatching { Diagnostics.close() }
        val cs = commandServer
        commandServer = null
        // Close the listener first, then the service (same order as LxBox).
        if (cs != null) {
            runCatching { cs.close() }
            runCatching { cs.closeService() }
        }
        DefaultNetworkMonitor.stop()
    }

    // --- CommandServerHandler -------------------------------------------------------------

    override fun serviceStop() {
        worker.execute { stopCore(); stopSelf() }
    }

    override fun serviceReload() {
        worker.execute {
            runCatching {
                val cs = commandServer ?: return@execute
                val config = ConfigBuilder.build(TunnelPaths(filesDir), TunnelSettings(this).options, Build.MODEL)
                cs.startOrReloadService(config, OverrideOptions())
            }.onFailure { AppLog.e(TAG, "reload failed", it) }
        }
    }

    override fun getSystemProxyStatus(): SystemProxyStatus = SystemProxyStatus()
    override fun setSystemProxyEnabled(enabled: Boolean) {}
    override fun connectSSHAgent(): Int = throw UnsupportedOperationException("no ssh agent")
    override fun triggerNativeCrash() {}
    override fun writeDebugMessage(message: String?) {
        if (message != null) AppLog.i(TAG, "core debug: $message")
    }

    // --- notification ---------------------------------------------------------------------

    private fun notificationText(): String =
        if (state == CoreState.Running) {
            getString(R.string.pinohub_service_running, TunnelSettings(this).options.proxyPort)
        } else {
            getString(R.string.pinohub_service_starting)
        }

    private fun startForegroundCompat() {
        val notification = buildNotification(notificationText())
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun updateNotification() {
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, buildNotification(notificationText()))
    }

    private fun buildNotification(text: String): Notification {
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL_SERVICE, getString(R.string.pinohub_channel_service), NotificationManager.IMPORTANCE_LOW),
        )
        val builder = Notification.Builder(this, CHANNEL_SERVICE)
            .setSmallIcon(R.drawable.pinohub_ic_stat)
            .setContentTitle("pinohub")
            .setContentText(text)
            .setOngoing(true)
        Hub.launchIntent()?.let { launch ->
            builder.setContentIntent(
                PendingIntent.getActivity(this, 0, launch, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
            )
        }
        val stop = PendingIntent.getService(
            this,
            1,
            Intent(this, TunnelService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        builder.addAction(
            Notification.Action.Builder(
                Icon.createWithResource(this, R.drawable.pinohub_ic_stat),
                getString(R.string.pinohub_stop),
                stop,
            ).build(),
        )
        return builder.build()
    }

    companion object {
        private const val TAG = "TunnelService"
        private const val CHANNEL_SERVICE = "pinohub-service"
        private const val NOTIFICATION_ID = 1
        const val ACTION_STOP = "dev.pinohub.hub.STOP"
        const val ACTION_RESTART = "dev.pinohub.hub.RESTART"

        @Volatile
        var state: CoreState = CoreState.Stopped
            private set

        @Volatile
        var lastError: String = ""
            private set

        /** `SystemClock.elapsedRealtime()` when the core last became Running. */
        @Volatile
        var runningSince: Long = 0
            private set

        /** How long the core has been running (0 when it is not). */
        fun uptimeMs(): Long = if (state == CoreState.Running) SystemClock.elapsedRealtime() - runningSince else 0

        private fun setState(s: CoreState, error: String) {
            if (s == CoreState.Running && state != CoreState.Running) runningSince = SystemClock.elapsedRealtime()
            state = s
            lastError = error
        }

        @Volatile
        private var libboxReady = false

        /** `Libbox.setup` must run once per process, before the first core. */
        @Synchronized
        private fun ensureLibbox(paths: TunnelPaths) {
            if (libboxReady) return
            paths.base.mkdirs()
            paths.temp.mkdirs()
            Libbox.setup(
                SetupOptions().apply {
                    basePath = paths.base.path
                    workingPath = paths.base.path
                    tempPath = paths.temp.path
                    fixAndroidStack = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P
                    logMaxLines = 3000
                    crashReportSource = "pinohub"
                },
            )
            libboxReady = true
        }

        fun start(context: Context) {
            TunnelSettings(context).wantRunning = true
            context.startForegroundService(Intent(context, TunnelService::class.java))
        }

        fun restart(context: Context) {
            TunnelSettings(context).wantRunning = true
            context.startForegroundService(Intent(context, TunnelService::class.java).setAction(ACTION_RESTART))
        }

        fun stop(context: Context) {
            TunnelSettings(context).wantRunning = false
            context.startService(Intent(context, TunnelService::class.java).setAction(ACTION_STOP))
        }

        fun coreVersion(): String = runCatching { Libbox.version() }.getOrDefault("?")
    }
}
