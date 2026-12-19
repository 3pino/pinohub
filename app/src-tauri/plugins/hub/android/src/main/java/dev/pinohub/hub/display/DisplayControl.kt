package dev.pinohub.hub.display

import java.io.BufferedReader
import java.io.IOException
import java.io.InputStreamReader
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket

/**
 * The line from this device to the PC that is joined to it by USB (docs/display.md): the device asks the PC to make
 * it its extra screen, and hears how far the PC has come. The PC listens on 127.0.0.1 on a port of its own and
 * `adb reverse` makes that port reachable here while the cable is in; the PC tells the port when it offers (see
 * [DisplayOffer]). Runs in the core's process (the screen asks through CoreApi).
 *
 * Lines, tab separated, one per line:
 *   device -> PC  `start <scale> <fps>`, `cancel`
 *   PC -> device  `state <off|preparing|running|error> <progress 0..100> <message>`, `ping` (every 2 seconds)
 */
object DisplayControl {
    data class State(val connected: Boolean, val state: String, val progress: Int, val message: String)

    private val NONE = State(false, "off", 0, "")

    /** The text shown when the line to the PC is not there. */
    const val NOT_JOINED = "PC と USB で接続していません"

    private val lock = Any()
    @Volatile private var link: Link? = null
    private var port = 0
    private var onLost: (() -> Unit)? = null

    @Volatile private var latest = NONE
    @Volatile private var openRequested = false

    /** `state ...` as a [State] (connected); null for any other line. */
    fun parseState(line: String): State? {
        val words = line.split('\t')
        if (words.size < 3 || words[0] != "state") return null
        val progress = words[2].toIntOrNull()?.coerceIn(0, 100) ?: return null
        return State(true, words[1], progress, words.getOrElse(3) { "" })
    }

    fun startLine(scale: Int, fps: Int): String = "start\t$scale\t$fps\n"

    const val CANCEL_LINE = "cancel\n"

    /** The PC offered itself on [controlPort]: the line is made (false when it cannot be), and [lost] is called when it ends. */
    fun offered(controlPort: Int, lost: () -> Unit): Boolean {
        synchronized(lock) {
            port = controlPort
            onLost = lost
            if (link?.port != controlPort) {
                link?.close()
                link = null
                connect()
            }
            return link != null
        }
    }

    /** The user tapped the offer: the screen opens its dialog (once). */
    fun requestOpen() {
        openRequested = true
    }

    fun takeOpenRequest(): Boolean {
        val was = openRequested
        openRequested = false
        return was
    }

    fun state(): State = if (link != null) latest else NONE

    /** Asks the PC to start. The error to show, or null when it was asked. */
    fun start(scale: Int, fps: Int): String? = send(startLine(scale, fps))

    fun cancel(): String? = send(CANCEL_LINE)

    private fun send(line: String): String? {
        synchronized(lock) {
            if (link == null && port > 0) connect()
            val active = link ?: return NOT_JOINED
            return try {
                active.write(line)
                null
            } catch (e: IOException) {
                active.close()
                NOT_JOINED
            }
        }
    }

    private fun connect() {
        if (port <= 0) return
        val socket = Socket()
        try {
            socket.connect(InetSocketAddress("127.0.0.1", port), 3_000)
            socket.tcpNoDelay = true
            // The PC pings every 2 seconds: a line that is silent for longer is gone (the cable was taken out)
            socket.soTimeout = DisplayProtocol.SILENCE_MS
        } catch (e: IOException) {
            runCatching { socket.close() }
            return
        }
        val made = Link(socket, port)
        link = made
        latest = State(true, "off", 0, "")
        Thread({ made.read() }, "display-control").apply { isDaemon = true }.start()
    }

    private class Link(private val socket: Socket, val port: Int) {
        private val out: OutputStream = socket.getOutputStream()

        fun write(line: String) {
            synchronized(out) {
                out.write(line.toByteArray())
                out.flush()
            }
        }

        fun read() {
            try {
                val reader = BufferedReader(InputStreamReader(socket.getInputStream()))
                while (true) {
                    val line = reader.readLine() ?: break
                    parseState(line)?.let { latest = it }
                }
            } catch (_: IOException) {
                // Ended, or silent for too long
            } finally {
                ended(this)
            }
        }

        fun close() {
            runCatching { socket.close() }
        }
    }

    private fun ended(ended: Link) {
        val lost: (() -> Unit)?
        synchronized(lock) {
            if (link !== ended) return
            link = null
            latest = NONE
            lost = onLost
        }
        ended.close()
        lost?.invoke()
    }
}
