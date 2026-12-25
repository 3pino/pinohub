package dev.pinohub.hub.tunnel

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.graphics.drawable.Icon
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R
import dev.pinohub.hub.push.PushClient
import io.nekohasekai.libbox.CommandServer
import io.nekohasekai.libbox.CommandServerHandler
import io.nekohasekai.libbox.Libbox
import io.nekohasekai.libbox.OverrideOptions
import io.nekohasekai.libbox.RoutePrefixIterator
import io.nekohasekai.libbox.SetupOptions
import io.nekohasekai.libbox.StringIterator
import io.nekohasekai.libbox.SystemProxyStatus
import io.nekohasekai.libbox.TunOptions
import java.util.concurrent.Executors

enum class CoreState { Stopped, Starting, Running, Stopping }

/**
 * Foreground service that hosts the core: a local proxy on 127.0.0.1 and the tailnet node.
 * With AdGuard it holds no VPN slot and coexists with AdGuard (which is the VPN). Without
 * AdGuard it is the VPN itself (a VpnService: the core asks for the interface in [openTun]).
 * The system also starts it as the always-on VPN (onBind is VpnService's).
 */
class TunnelService : VpnService(), CommandServerHandler {

    private val worker = Executors.newSingleThreadExecutor()
    private var commandServer: CommandServer? = null
    private var tunFd: ParcelFileDescriptor? = null

    override fun onCreate() {
        super.onCreate()
        Hub.init(this)
    }

    /** Another app took the VPN (or the user turned pinohub's off in Android's settings). */
    override fun onRevoke() {
        AppLog.w(TAG, "VPN revoked", change = true)
        TunnelSettings(this).wantRunning = false
        worker.execute {
            stopCore()
            lastError = "他のアプリが VPN を開始したため、停止しました"
            stopSelf()
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent == null) {
            // The system brought the service back after it killed the process (START_STICKY)
            AppLog.i(TAG, "restarted by the system (want running: ${TunnelSettings(this).wantRunning})", change = true)
            if (!TunnelSettings(this).wantRunning) {
                stopSelf()
                return START_NOT_STICKY
            }
        }
        when (intent?.action) {
            ACTION_STOP -> {
                TunnelSettings(this).wantRunning = false
                Recovery.cancel(this)
                worker.execute { stopCore(); stopSelf() }
            }
            ACTION_RESTART -> {
                val allowVpn = intent.getBooleanExtra(EXTRA_ALLOW_VPN, true)
                TunnelSettings(this).wantRunning = allowVpn
                if (allowVpn) Recovery.schedule(this)
                startForegroundCompat()
                worker.execute {
                    if (state != CoreState.Stopped) {
                        setState(CoreState.Stopping, "")
                        stopGuarded()
                        setState(CoreState.Stopped, "")
                    }
                    startCore(allowVpn)
                }
            }
            else -> {
                val allowVpn = intent?.getBooleanExtra(EXTRA_ALLOW_VPN, true) ?: true
                // Set here, in the core's process, not by the caller: the screen runs in a process of
                // its own, and the core's copy of the settings would not see its write.
                if (intent != null) TunnelSettings(this).wantRunning = allowVpn
                if (allowVpn) Recovery.schedule(this)
                startForegroundCompat()
                if (state == CoreState.Stopped) {
                    // Checked again on the worker: two starts in a row (the system's restart and the
                    // recovery job, say) must not start the core twice
                    worker.execute { if (state == CoreState.Stopped) startCore(allowVpn) }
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

    private fun startCore(allowVpn: Boolean) {
        setState(CoreState.Starting, "")
        AppLog.i(TAG, "starting core ${coreVersion()}", change = true)
        try {
            val paths = TunnelPaths(filesDir)
            ensureLibbox(paths)
            val options = TunnelSettings(this).effectiveOptions
            val useTun = options.ownVpn && allowVpn
            if (useTun && prepare(this) != null) error("VPN の許可がありません。アプリから起動してください")
            val config = ConfigBuilder.build(paths, options, Build.MODEL, allowTun = allowVpn)
            // Keep the previous run's log for the report (apart, when that run ended unexpectedly)
            CoreLogs.archive(paths, ExitReasons.list(this).firstOrNull())
            paths.running.writeText(System.currentTimeMillis().toString())

            DefaultNetworkMonitor.start {
                AppLog.i(TAG, "default interface switched: resetNetwork()", change = true)
                runCatching { commandServer?.resetNetwork() }
            }

            val cs = CommandServer(this, TunnelPlatform(applicationContext) { openTun(it) })
            cs.start()
            commandServer = cs
            cs.startOrReloadService(config, OverrideOptions())
            runningOptions = options
            runningAllowVpn = allowVpn
            runningVpn = useTun
            setState(CoreState.Running, "")
            AppLog.i(TAG, "core running", change = true)
            updateNotification()
            // Messages and clips from 3pino Works Server, through the proxy that just opened
            PushClient.start(applicationContext, options.proxyPort)
        } catch (t: Throwable) {
            // The core's words say what is wrong with its config (the secrets are masked in them)
            AppLog.e(TAG, "start failed", t, withMessage = true, change = true)
            stopGuarded()
            setState(CoreState.Stopped, t.message ?: t.javaClass.simpleName)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    private fun stopCore() {
        if (state == CoreState.Stopped) return
        setState(CoreState.Stopping, "")
        AppLog.i(TAG, "stopping core", change = true)
        stopGuarded()
        setState(CoreState.Stopped, "")
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    /**
     * [stopCoreInner] with a time limit. If a call into the core never returns, the screen would
     * say "stopping" forever and the VPN interface would stay up with nothing behind it (the tailnet
     * and its DNS stop working). Then: log where it hangs, free the interface, and end the process
     * (the core cannot be started again in a process where it did not stop).
     */
    private fun stopGuarded() {
        if (StopWatchdog.run(STOP_TIMEOUT_MS) { stopCoreInner() }) return
        AppLog.e(TAG, "stopping the core did not finish in ${STOP_TIMEOUT_MS / 1000}s; threads:\n${StopWatchdog.threadDump()}")
        runCatching { tunFd?.close() }
        tunFd = null
        TunnelSettings(this).wantRunning = false
        lastError = "停止が終わらなかったため、アプリを終了しました"
        stopSelf()
        Thread.sleep(500)
        Process.killProcess(Process.myPid())
    }

    private fun stopCoreInner() {
        runCatching { PushClient.stop() }
        runCatching { Diagnostics.close() }
        val cs = commandServer
        commandServer = null
        // Close the listener first, then the service (same order as LxBox).
        if (cs != null) {
            runCatching { cs.close() }
            runCatching { cs.closeService() }
        }
        runCatching { tunFd?.close() }
        tunFd = null
        runningOptions = null
        runningAllowVpn = true
        runningVpn = false
        DefaultNetworkMonitor.stop()
        // Last: when something above hangs, the marker stays and the next start keeps this run's log
        runCatching { TunnelPaths(filesDir).running.delete() }
    }

    // --- the VPN interface (only without AdGuard) -------------------------------------------

    /** Called by the core (a Go thread) for the tun inbound; returns the interface's fd. */
    private fun openTun(options: TunOptions): Int {
        if (prepare(this) != null) error("VPN permission missing")
        val builder = Builder()
            .setSession("pinohub")
            .setMtu(options.mtu)
        if (Build.VERSION.SDK_INT >= 29) builder.setMetered(false)
        options.inet4Address.forEach { builder.addAddress(it.address(), it.prefix()) }
        options.inet6Address.forEach { builder.addAddress(it.address(), it.prefix()) }
        if (options.autoRoute) {
            options.dnsServerAddress.forEach { builder.addDnsServer(it) }
            // The ranges already have the excluded ones taken out (they work on every API level).
            var v4 = 0
            options.inet4RouteRange.forEach { builder.addRoute(it.address(), it.prefix()); v4++ }
            if (v4 == 0) builder.addRoute("0.0.0.0", 0)
            var v6 = 0
            options.inet6RouteRange.forEach { builder.addRoute(it.address(), it.prefix()); v6++ }
            if (v6 == 0) builder.addRoute("::", 0)
            options.excludePackage.forEach { pkg ->
                try {
                    builder.addDisallowedApplication(pkg)
                } catch (_: PackageManager.NameNotFoundException) {
                    // Not installed: nothing to leave out.
                }
            }
        }
        // pinohub's own sockets (Tailscale, the hop to AdGuard VPN) go to the physical network.
        builder.addDisallowedApplication(packageName)
        Hub.launchIntent()?.let { launch ->
            builder.setConfigureIntent(PendingIntent.getActivity(this, 2, launch, PendingIntent.FLAG_IMMUTABLE))
        }
        val pfd = builder.establish() ?: error("VPN permission missing or revoked")
        runCatching { tunFd?.close() }
        tunFd = pfd
        AppLog.i(TAG, "VPN interface up", change = true)
        return pfd.fd
    }

    private inline fun RoutePrefixIterator.forEach(f: (io.nekohasekai.libbox.RoutePrefix) -> Unit) {
        while (hasNext()) f(next())
    }

    private inline fun StringIterator.forEach(f: (String) -> Unit) {
        while (hasNext()) f(next())
    }

    // --- CommandServerHandler -------------------------------------------------------------

    override fun serviceStop() {
        worker.execute { stopCore(); stopSelf() }
    }

    override fun serviceReload() {
        worker.execute {
            runCatching {
                val cs = commandServer ?: return@execute
                val config = ConfigBuilder.build(TunnelPaths(filesDir), TunnelSettings(this).effectiveOptions, Build.MODEL, allowTun = runningAllowVpn)
                cs.startOrReloadService(config, OverrideOptions())
            }.onFailure { AppLog.e(TAG, "reload failed", it, withMessage = true, change = true) }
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
        // A restart from the background can be refused (Android 12+); an uncaught exception here
        // would end the process, and the service would not come back at all
        try {
            if (Build.VERSION.SDK_INT >= 34) {
                startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
        } catch (t: Throwable) {
            AppLog.e(TAG, "startForeground was refused", t, withMessage = true)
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
        private const val STOP_TIMEOUT_MS = 10_000L
        private const val CHANNEL_SERVICE = "pinohub-service"
        private const val NOTIFICATION_ID = 1
        // The same names as the screen's (dev.pinohub.hub.core.Core), which sends them without this class
        const val ACTION_STOP = dev.pinohub.hub.core.Core.ACTION_STOP
        const val ACTION_RESTART = dev.pinohub.hub.core.Core.ACTION_RESTART
        const val EXTRA_ALLOW_VPN = dev.pinohub.hub.core.Core.EXTRA_ALLOW_VPN

        @Volatile
        var state: CoreState = CoreState.Stopped
            private set

        @Volatile
        var lastError: String = ""
            private set

        /** The options the running core was started with (companion apps that are missing left out). */
        @Volatile
        var runningOptions: TunnelOptions? = null
            private set

        /** Whether the running core was allowed to open its own VPN (false during onboarding login). */
        @Volatile
        var runningAllowVpn: Boolean = true
            private set

        /** Whether the running core currently holds the VPN interface (ownVpn && allowVpn). */
        @Volatile
        var runningVpn: Boolean = false
            private set

        /** Whether starting with [o] needs the user's VPN consent first (an Intent to show), or null. */
        fun vpnConsent(context: Context, o: TunnelOptions, allowVpn: Boolean = true): Intent? =
            if (o.ownVpn && allowVpn) prepare(context) else null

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

        /*
         * start / restart / stop only send the intent: the service itself saves `wantRunning`
         * (onStartCommand), so that these work from the screen's process too (dev.pinohub.hub.core.Core).
         */
        fun start(context: Context, allowVpn: Boolean = true) {
            context.startForegroundService(Intent(context, TunnelService::class.java).putExtra(EXTRA_ALLOW_VPN, allowVpn))
        }

        fun restart(context: Context, allowVpn: Boolean = true) {
            context.startForegroundService(
                Intent(context, TunnelService::class.java).setAction(ACTION_RESTART).putExtra(EXTRA_ALLOW_VPN, allowVpn),
            )
        }

        fun stop(context: Context) {
            context.startService(Intent(context, TunnelService::class.java).setAction(ACTION_STOP))
        }

        fun coreVersion(): String = runCatching { Libbox.version() }.getOrDefault("?")
    }
}
