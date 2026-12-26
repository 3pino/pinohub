package dev.pinohub.hub.link

import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.Diagnostics
import java.net.URL
import java.util.concurrent.Executors

/**
 * What the apps are told of the tailnet (development/link.md): its state, and whether the server's device is
 * online. No device's name or address leaves pinohub.
 */
object Reach {
    /**
     * An app may ask on its main thread (a broadcast receiver), and waits for the whole answer: when the core takes
     * longer than this, the answer goes without the tailnet.
     */
    private const val ASK_TIMEOUT_MS = 200L

    /** A question the core has not answered in this long is left behind. */
    private const val GIVE_UP_MS = 30_000L

    private val asker = BoundedAsk<Diagnostics.Tailscale>(
        ASK_TIMEOUT_MS,
        GIVE_UP_MS,
        Executors.newCachedThreadPool { r -> Thread(r, "pinohub-link-tailnet").apply { isDaemon = true } },
    ) { Diagnostics.tailscale() }

    /** The core's answer; null when it gives none in time. */
    fun ask(): Diagnostics.Tailscale? = asker.ask()?.takeIf { it.error.isEmpty() }

    /**
     * `off`, `starting`, `login`, `approval` or `running`; empty when the running core does not say.
     * [backend]: Tailscale's state, null when it could not be asked.
     */
    fun tailnet(core: CoreState, backend: String?): String = when (core) {
        CoreState.Stopped, CoreState.Stopping -> "off"
        CoreState.Starting -> "starting"
        CoreState.Running -> when (backend) {
            null -> ""
            "Running" -> "running"
            "NeedsLogin" -> "login"
            "NeedsMachineAuth" -> "approval"
            "Stopped" -> "off"
            else -> "starting"
        }
    }

    /**
     * `online`, `offline` or `unknown`: the device of [url]'s host, by its tailnet address, its full name or (a
     * host without a dot) its short name. [selfNames]: this device's address and name (the server may be here).
     */
    fun serverPeer(url: String, selfNames: List<String>, peers: List<Diagnostics.Peer>): String {
        val host = runCatching { URL(url).host }.getOrNull()?.let(::normal)?.ifEmpty { null } ?: return "unknown"
        val short = !host.contains('.') && !host.contains(':')
        fun isHost(name: String) = normal(name).let { it == host || (short && it.substringBefore('.') == host) }
        if (selfNames.any(::isHost)) return "online"
        val found = peers.filter { it.ip == host || isHost(it.dns.ifEmpty { it.name }) }
        return when {
            found.isEmpty() -> "unknown"
            found.any { it.online } -> "online"
            else -> "offline"
        }
    }

    private fun normal(name: String): String = name.trim('[', ']').trimEnd('.').lowercase()
}
