package dev.pinohub.hub.display

import dev.pinohub.hub.tunnel.Diagnostics
import java.io.BufferedReader
import java.io.IOException
import java.io.InputStreamReader
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.Socket

/**
 * The line from this device to the PC that is joined to it by USB (development/display.md): the device asks the PC to make
 * it its extra screen, and hears how far the PC has come. The PC listens on 127.0.0.1 on a port of its own and
 * `adb reverse` makes that port reachable here while the cable is in; the PC tells the port when it offers (see
 * [DisplayOffer]). Runs in the core's process (the screen asks through CoreApi).
 *
 * Lines, tab separated, one per line:
 *   device -> PC  `start <scale> <fps>`, `cancel`, `who <address,address...>` (this device's addresses on the tailnet)
 *   PC -> device  `state <off|preparing|running|error> <progress 0..100> <message>`, `who <address>` (the PC's address
 *                 on the tailnet), `ping` (every 2 seconds)
 *
 * `who` is how each end knows which device of the tailnet is the one on the cable: the list of devices shows the
 * button for an extra screen on that device only.
 */
object DisplayControl {
    data class State(val connected: Boolean, val state: String, val progress: Int, val message: String)

    private val NONE = State(false, "off", 0, "")

    const val NOT_JOINED = "PC と USB で接続していません"

    private val lock = Any()
    @Volatile private var link: Link? = null
    private var port = 0
    private var onLost: (() -> Unit)? = null

    @Volatile private var latest = NONE
    @Volatile private var openRequested = false

    @Volatile private var peer: List<String> = emptyList()

    /** Empty while the tailnet is not up. */
    @Volatile var ownAddresses: () -> List<String> = {
        runCatching { Diagnostics.tailscale().let { if (it.running) it.selfIps else emptyList() } }.getOrDefault(emptyList())
    }

    private const val MAX_ADDRESSES = 8
    private val ADDRESS = Regex("^(\\d{1,3}(\\.\\d{1,3}){3}|[0-9a-fA-F:.]*:[0-9a-fA-F:.]*)$")

    /** Only what looks like an address is taken. */
    fun parseWho(line: String): List<String>? {
        val words = line.trimEnd().split('\t')
        if (words.size < 2 || words[0] != "who") return null
        return words[1].split(',').map { it.trim() }.filter { ADDRESS.matches(it) }.take(MAX_ADDRESSES)
    }

    fun whoLine(addresses: List<String>): String = "who\t${addresses.joinToString(",")}\n"

    fun peerAddresses(): List<String> = if (link != null) peer else emptyList()

    fun parseState(line: String): State? {
        val words = line.split('\t')
        if (words.size < 3 || words[0] != "state") return null
        val progress = words[2].toIntOrNull()?.coerceIn(0, 100) ?: return null
        return State(true, words[1], progress, words.getOrElse(3) { "" })
    }

    /** The last word says that the number is the chosen Hz (0: none chosen); a device from before says none. */
    fun startLine(scale: Int, hz: Int): String = "start\t$scale\t$hz\thz\n"

    const val CANCEL_LINE = "cancel\n"

    /** False when the line cannot be made. [lost] is called when it ends. */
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

    fun requestOpen() {
        openRequested = true
    }

    fun takeOpenRequest(): Boolean {
        val was = openRequested
        openRequested = false
        return was
    }

    fun state(): State = if (link != null) latest else NONE

    /** Returns the error to show, or null when the PC was asked. */
    fun start(scale: Int, hz: Int): String? = send(startLine(scale, hz))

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
        peer = emptyList()
        Thread({ made.read() }, "display-control").apply { isDaemon = true }.start()
        Thread({ announce(made) }, "display-control-who").apply { isDaemon = true }.start()
    }

    /**
     * The addresses are not known while the tailnet is not up: asked again until they are, and now and then after (they
     * may change).
     */
    private fun announce(made: Link) {
        var told = emptyList<String>()
        while (link === made) {
            val now = ownAddresses()
            if (now.isNotEmpty() && now != told) {
                try {
                    made.write(whoLine(now))
                    told = now
                } catch (_: IOException) {
                    return
                }
            }
            try {
                Thread.sleep(if (told.isEmpty()) 2_000L else 30_000L)
            } catch (_: InterruptedException) {
                return
            }
        }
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
                    parseWho(line)?.let { peer = it }
                }
            } catch (_: IOException) {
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
            peer = emptyList()
            lost = onLost
        }
        ended.close()
        lost?.invoke()
    }
}
