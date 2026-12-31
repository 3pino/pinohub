package dev.pinohub.hub.push

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.pinohub.hub.DeviceName
import dev.pinohub.hub.installer.Catalog
import dev.pinohub.hub.link.Link
import dev.pinohub.hub.sync.SyncCore
import dev.pinohub.hub.tunnel.Diagnostics
import dev.pinohub.hub.tunnel.TunnelSettings
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.net.InetSocketAddress
import java.net.Proxy
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

/**
 * The one WebSocket to 3pino Works Server, while the service runs. It goes through pinohub's own
 * local proxy, so the server's tailnet name and address work in every mode (with or without
 * AdGuard). Messages are handed on by [Delivery], then confirmed (ack). Connects again by itself,
 * waiting longer after each failure (up to a minute).
 */
object PushClient {
    private const val TAG = "PushClient"
    private const val MIN_BACKOFF_MS = 2_000L
    private const val MAX_BACKOFF_MS = 60_000L
    /** How long an HTTP API call may stay silent (not the whole transfer: files have no size limit). */
    private const val API_IDLE_SECONDS = 120L
    /** How often the tailnet's state is read for a new name of this device (also when no screen reads it). */
    private const val NAME_CHECK_MS = 10 * 60_000L
    private const val CLOSED = "サーバーが接続を閉じました"

    enum class State { OFF, CONNECTING, CONNECTED }

    @Volatile var state = State.OFF
        private set
    @Volatile var error = ""
        private set
    /** The server's name for this user, once connected. */
    @Volatile var login = ""
        private set
    /** The connected server takes `up` messages. */
    @Volatile var serverTakesUp = false
        private set

    private val scheduler = Executors.newSingleThreadScheduledExecutor()
    private var context: Context? = null
    private var client: OkHttpClient? = null
    private var api: OkHttpClient? = null
    private var server = ""
    private var socket: WebSocket? = null
    private var retry: ScheduledFuture<*>? = null
    private var nameCheck: ScheduledFuture<*>? = null
    /** The hello the connection sent; null: none sent. */
    private var saidHello: String? = null
    /** An app was installed, updated or removed: the hello says the versions of the apps of 3pino Works. */
    private val installs = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            scheduler.execute(::helloChanged)
        }
    }
    private var generation = 0
    private var backoffMs = MIN_BACKOFF_MS
    private val history = ConnectionLog()

    /** Starts (or restarts) with the saved server, through the proxy at 127.0.0.1:[proxyPort]. */
    @Synchronized
    fun start(ctx: Context, proxyPort: Int) {
        stop()
        history.reset()
        val url = TunnelSettings(ctx).serverUrl
        if (url.isEmpty()) return
        context = ctx.applicationContext
        ctx.applicationContext.registerReceiver(
            installs,
            IntentFilter(Intent.ACTION_PACKAGE_ADDED).apply {
                addAction(Intent.ACTION_PACKAGE_REPLACED)
                addAction(Intent.ACTION_PACKAGE_REMOVED)
                addDataScheme("package")
            },
        )
        server = url
        client = OkHttpClient.Builder()
            .proxy(Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", proxyPort)))
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .pingInterval(45, TimeUnit.SECONDS)
            .build()
        api = client?.let { apiClient(it) }
        backoffMs = MIN_BACKOFF_MS
        nameCheck = scheduler.scheduleWithFixedDelay(::checkName, NAME_CHECK_MS, NAME_CHECK_MS, TimeUnit.MILLISECONDS)
        connect(generation)
    }

    /** On a thread of its own: the core may be slow to answer, and the reconnects wait on the scheduler. */
    private fun checkName() {
        Thread({
            runCatching { Diagnostics.tailscale() }
            helloChanged()
        }, "pinohub-device-name").start()
    }

    /** What the server was told (this device's name, the apps' versions) no longer holds: connects again, which says it anew. */
    @Synchronized
    fun helloChanged() {
        val ctx = context ?: return
        val said = saidHello ?: return
        if (client == null || said == hello(ctx)) return
        generation++
        retry?.cancel(false)
        retry = null
        socket?.close(1000, null)
        socket = null
        saidHello = null
        serverTakesUp = false
        connect(generation)
    }

    private fun hello(ctx: Context): String {
        // The apps of 3pino Works on this device, with their versions
        val apps = Catalog.ENTRIES
            .mapNotNull { app -> Companions.versionName(ctx, app.pkg)?.let { app.id to it } }
            .toMap()
        val os = "Android ${Build.VERSION.RELEASE}"
        return PushProtocol.hello(TunnelSettings(ctx).deviceId, DeviceName.shown(ctx), os, apps)
    }

    @Synchronized
    private fun said(gen: Int, hello: String) {
        if (gen == generation) saidHello = hello
    }

    @Synchronized
    fun stop() {
        generation++
        retry?.cancel(false)
        retry = null
        nameCheck?.cancel(false)
        nameCheck = null
        // Not registered while no server was set
        context?.let { runCatching { it.unregisterReceiver(installs) } }
        saidHello = null
        socket?.close(1000, null)
        socket = null
        client = null
        api = null
        state = State.OFF
        error = ""
        login = ""
        serverTakesUp = false
    }

    /**
     * Sends an app's message to the server ([PushProtocol.up]). Null when it went out; otherwise why
     * not: `not_connected` or `server_old`. The server's answer, if any, comes back as a push for that app.
     */
    @Synchronized
    fun sendUp(app: String, data: org.json.JSONObject): String? {
        val ws = socket
        if (state != State.CONNECTED || ws == null) return "not_connected"
        if (!serverTakesUp) return "server_old"
        return if (ws.send(PushProtocol.up(app, data))) null else "not_connected"
    }

    /** The client for the server's HTTP API (same proxy), while running. */
    fun http(): Pair<OkHttpClient, String>? = synchronized(this) { api?.let { it to server } }

    /**
     * The WebSocket waits for messages with no read timeout; an HTTP call must not, or one that gets no
     * answer holds back every later copy (CopyReader sends one at a time).
     */
    internal fun apiClient(socketClient: OkHttpClient): OkHttpClient =
        socketClient.newBuilder().readTimeout(API_IDLE_SECONDS, TimeUnit.SECONDS).build()

    @Synchronized
    private fun connect(gen: Int) {
        if (gen != generation) return
        val c = client ?: return
        state = State.CONNECTING
        val request = runCatching { Request.Builder().url(PushProtocol.wsUrl(server)).build() }.getOrElse {
            error = "サーバーのアドレスが不正です"
            state = State.OFF
            return
        }
        socket = c.newWebSocket(request, Listener(gen))
    }

    /** [why] goes to the log, [shown] to the screen (empty: what it shows stays). */
    @Synchronized
    private fun lost(gen: Int, why: String, shown: String = why) {
        if (gen != generation) return
        history.lost(why, wasConnected = state == State.CONNECTED)?.let { AppLog.w(TAG, it, change = true) }
        socket = null
        saidHello = null
        state = State.CONNECTING
        serverTakesUp = false
        if (shown.isNotEmpty()) error = shown
        val wait = backoffMs
        backoffMs = (backoffMs * 2).coerceAtMost(MAX_BACKOFF_MS)
        retry = scheduler.schedule({ connect(gen) }, wait, TimeUnit.MILLISECONDS)
    }

    private class Listener(private val gen: Int) : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            val ctx = context ?: return
            // Read first: the first connection may come before anything else has read the name
            runCatching { Diagnostics.tailscale() }
            val hello = hello(ctx)
            webSocket.send(hello)
            said(gen, hello)
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            if (gen != generation) return
            val ctx = context ?: return
            when (val m = PushProtocol.parse(text)) {
                is PushProtocol.Incoming.Ready -> {
                    val line = synchronized(PushClient) {
                        state = State.CONNECTED
                        error = ""
                        login = m.login
                        serverTakesUp = m.up
                        backoffMs = MIN_BACKOFF_MS
                        history.connected(m.login)
                    }
                    AppLog.i(TAG, line, change = true)
                    // The apps learn who we are on the server
                    Link.announce(ctx)
                    // What was not told while there was no connection
                    SyncCore.wake(ctx)
                }
                is PushProtocol.Incoming.Msg -> {
                    val settings = TunnelSettings(ctx)
                    if (m.seq > settings.lastSeq) {
                        val result = runCatching { Delivery.deliver(ctx, m) }
                            .getOrElse { "failed: ${it.javaClass.simpleName}" }
                        AppLog.i(TAG, "message ${m.seq} for ${m.app}: $result")
                        settings.lastSeq = m.seq
                    }
                    webSocket.send(PushProtocol.ack(m.seq))
                }
                is PushProtocol.Incoming.Error -> {
                    AppLog.w(TAG, "server: ${m.message}")
                    error = m.message
                }
                PushProtocol.Incoming.Unknown -> {}
            }
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            // A connection that worked and then closed is not an error to show; a server that said why keeps its own words
            lost(gen, CLOSED, shown = if (state == State.CONNECTED) "" else error.ifEmpty { CLOSED })
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            val why = when {
                response?.code == 401 -> "サーバーがこのデバイスを tailnet の利用者として確認できません"
                response?.code == 404 -> "サーバーに Pinohub の機能がありません（サーバーの更新が必要です）"
                response != null -> "サーバーに接続できません（HTTP ${response.code}）"
                else -> "サーバーに接続できません（${t.message ?: t.javaClass.simpleName}）"
            }
            lost(gen, why)
        }
    }
}
