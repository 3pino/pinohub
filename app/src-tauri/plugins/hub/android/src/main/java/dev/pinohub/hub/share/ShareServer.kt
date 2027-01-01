package dev.pinohub.hub.share

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.PowerManager
import android.os.SystemClock
import dev.pinohub.hub.AppLog
import dev.threepino.shizuku.ShizukuShell
import java.net.InetAddress
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.SSLSocket

/**
 * Listens on 127.0.0.1 for the approved sources: the core hands it the tailnet's connections to the port, from the
 * approved nodes only ([ShareRules]). TLS both ways; the lines are those of the PC's `share/wire.rs`. One source at
 * a time: a new connection replaces the old one.
 */
class ShareServer(context: Context, private val approvals: ShareApprovals) {
    private val ctx = context.applicationContext
    private var server: SSLServerSocket? = null
    private var current: Connection? = null

    @Synchronized
    fun start() {
        if (server != null) return
        runCatching {
            val socket = ShareKey.tls().serverSocketFactory
                .createServerSocket(ShareRules.PORT, 4, InetAddress.getByName("127.0.0.1")) as SSLServerSocket
            socket.needClientAuth = true
            server = socket
            Thread({ accept(socket) }, "pinohub-share-accept").apply { isDaemon = true }.start()
        }.onFailure { AppLog.w(TAG, "not listening: ${it.javaClass.simpleName}", change = true) }
    }

    @Synchronized
    fun stop() {
        runCatching { server?.close() }
        server = null
        current?.close()
        current = null
    }

    /** Ends the connection of a certificate which is no longer approved. */
    @Synchronized
    fun closeUnapproved() {
        val connection = current ?: return
        if (connection.cert?.let(approvals::of) == null) {
            connection.close()
            current = null
        }
    }

    private fun accept(socket: SSLServerSocket) {
        while (true) {
            val client = runCatching { socket.accept() as SSLSocket }.getOrNull() ?: return
            Thread({ Connection(client).run() }, "pinohub-share").apply { isDaemon = true }.start()
        }
    }

    @Synchronized
    private fun take(connection: Connection) {
        current?.close()
        current = connection
    }

    private inner class Connection(private val socket: SSLSocket) {
        @Volatile var cert: String? = null
            private set
        private val writer = Executors.newSingleThreadScheduledExecutor { Thread(it, "pinohub-share-write") }
        @Volatile private var session: ShareSession? = null
        @Volatile private var heard = SystemClock.elapsedRealtime()
        private var told = ""

        fun run() {
            var screen: BroadcastReceiver? = null
            try {
                socket.soTimeout = HANDSHAKE_MS
                socket.tcpNoDelay = true
                socket.startHandshake()
                socket.soTimeout = 0
                val theirs = Base64.getEncoder().encodeToString(socket.session.peerCertificates[0].encoded)
                cert = theirs
                val approval = approvals.of(theirs)
                if (approval == null) {
                    socket.outputStream.write("unapproved\n".toByteArray())
                    return
                }
                take(this)
                session = ShareSession(ctx, approval.name, ::write, ShareReceiver.revoke(ctx, theirs))
                screen = object : BroadcastReceiver() {
                    override fun onReceive(context: Context, intent: Intent) = sendState()
                }.also {
                    ctx.registerReceiver(
                        it,
                        IntentFilter(Intent.ACTION_SCREEN_ON).apply { addAction(Intent.ACTION_SCREEN_OFF) },
                    )
                }
                sendState()
                writer.scheduleWithFixedDelay(::watch, 1, 1, TimeUnit.SECONDS)
                read()
            } catch (t: Throwable) {
                AppLog.i(TAG, "a connection ended: ${t.javaClass.simpleName}", change = true)
            } finally {
                screen?.let { runCatching { ctx.unregisterReceiver(it) } }
                session?.close()
                session = null
                runCatching { socket.close() }
                writer.shutdownNow()
            }
        }

        private fun read() {
            val lines = socket.inputStream.bufferedReader()
            while (true) {
                val line = lines.readLine() ?: return
                heard = SystemClock.elapsedRealtime()
                when {
                    line == "ping" -> {
                        write("pong")
                        sendState()
                    }
                    line.startsWith("enter ") && state() != "ok" -> {
                        sendState()
                        write("back")
                    }
                    else -> session?.line(line)
                }
            }
        }

        /** A source which says nothing is gone: what it holds down is lifted. It speaks often while it controls. */
        private fun watch() {
            val limit = if (session?.active == true) ACTIVE_MS else IDLE_MS
            if (SystemClock.elapsedRealtime() - heard > limit) close()
        }

        private fun state(): String = when {
            ShizukuShell.state(ctx) != ShizukuShell.State.READY -> "shizuku"
            !ctx.getSystemService(PowerManager::class.java).isInteractive -> "screen"
            else -> "ok"
        }

        private fun sendState() {
            runCatching {
                writer.execute {
                    val now = state()
                    if (now != told) {
                        told = now
                        send("state $now")
                        if (now != "ok") session?.takeBack()
                    }
                }
            }
        }

        /** Does not block, and may be called from the main thread. */
        private fun write(line: String) {
            runCatching { writer.execute { send(line) } }
        }

        private fun send(line: String) {
            runCatching {
                socket.outputStream.write("$line\n".toByteArray())
                socket.outputStream.flush()
            }
        }

        fun close() {
            runCatching { socket.close() }
        }
    }

    private companion object {
        const val TAG = "Share"
        const val HANDSHAKE_MS = 10_000

        /** As the PC pings: each second while it controls, else every 20 s. */
        const val ACTIVE_MS = 5_000L
        const val IDLE_MS = 60_000L
    }
}
