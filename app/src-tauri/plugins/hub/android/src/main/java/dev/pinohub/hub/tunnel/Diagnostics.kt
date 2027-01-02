package dev.pinohub.hub.tunnel

import dev.pinohub.hub.DeviceName
import dev.pinohub.hub.Hub
import io.nekohasekai.libbox.CommandClient
import io.nekohasekai.libbox.CommandClientHandler
import io.nekohasekai.libbox.CommandClientOptions
import io.nekohasekai.libbox.ConnectionEvents
import io.nekohasekai.libbox.DnsQuery
import io.nekohasekai.libbox.LogIterator
import io.nekohasekai.libbox.OutboundGroupItemIterator
import io.nekohasekai.libbox.OutboundGroupIterator
import io.nekohasekai.libbox.StatusMessage
import io.nekohasekai.libbox.StringIterator
import dev.pinohub.hub.share.ShareNodes
import io.nekohasekai.libbox.TailscalePeer
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.URL

/** All calls block. */
object Diagnostics {

    /**
     * [dns]: the device's name on the tailnet, like `host.tail1234.ts.net` (no trailing dot); empty if unknown.
     * [os]: what the device runs, as Tailscale says it (`android`, `windows`, ...); empty if unknown.
     */
    data class Peer(val name: String, val online: Boolean, val path: String, val ip: String, val dns: String = "", val os: String = "")

    data class Tailscale(
        /** Tailscale's backend state (`Running`, `NeedsLogin`, ...); empty while starting. */
        val state: String,
        val stateText: String,
        val network: String,
        val selfName: String,
        val selfIps: List<String>,
        val authUrl: String,
        val health: List<String>,
        val peers: List<Peer>,
        /** Set when the status could not be read. */
        val error: String = "",
        /** This device's name on the tailnet, like `host.tail1234.ts.net`; empty if unknown. */
        val selfDns: String = "",
    ) {
        val running get() = state == "Running"
    }

    /** [settling]: just started and not everything is fine yet; the screen shows "starting", not the problems. */
    class Status(val tailscale: Tailscale, val checks: List<Checks.Item>, val settling: Boolean)

    // No lock around the client: a connect that does not return (the core is going down) must not
    // keep close() from running, or stopping the core waits for it forever.
    private val client = java.util.concurrent.atomic.AtomicReference<CommandClient?>(null)

    private object NoopHandler : CommandClientHandler {
        override fun clearLogs() {}
        override fun connected() {}
        override fun disconnected(message: String?) {}
        override fun initializeClashMode(modes: StringIterator?, current: String?) {}
        override fun setDefaultLogLevel(level: Int) {}
        override fun updateClashMode(mode: String?) {}
        override fun writeConnectionEvents(events: ConnectionEvents?) {}
        override fun writeDNSQuery(query: DnsQuery?) {}
        override fun writeGroups(groups: OutboundGroupIterator?) {}
        override fun writeLogs(logs: LogIterator?) {}
        override fun writeOutbounds(outbounds: OutboundGroupItemIterator?) {}
        override fun writeStatus(status: StatusMessage?) {}
    }

    private fun ensureClient(): CommandClient {
        client.get()?.let { return it }
        val c = CommandClient(NoopHandler, CommandClientOptions())
        c.connect()
        if (client.compareAndSet(null, c)) return c
        // Another thread was first (or close() ran meanwhile): use theirs
        runCatching { c.disconnect() }
        return client.get() ?: c
    }

    /** Does not wait: a disconnect that hangs hangs its own thread only. */
    fun close() {
        val c = client.getAndSet(null) ?: return
        Thread({ runCatching { c.disconnect() } }, "pinohub-diag-close").apply { isDaemon = true }.start()
    }

    fun tailscale(): Tailscale {
        try {
            val st = ensureClient().getTailscaleStatus(ConfigBuilder.TAG_TS)
                ?: return Tailscale("", "", "", "", emptyList(), "", emptyList(), emptyList())
            val self = st.self
            val health = mutableListOf<String>()
            val h = st.health()
            while (h != null && h.hasNext()) health.add(h.next())

            val all = mutableListOf<TailscalePeer>()
            val groups = st.userGroups()
            while (groups != null && groups.hasNext()) {
                val peerIt = groups.next().peers()
                while (peerIt != null && peerIt.hasNext()) all.add(peerIt.next())
            }
            val peers = all.filter { it.stableID != self?.stableID }
                .sortedWith(compareByDescending<TailscalePeer> { it.online }.thenBy { it.hostName.orEmpty() })
                .map {
                    Peer(
                        name = it.hostName.orEmpty(),
                        online = it.online,
                        path = if (it.online) it.path.orEmpty().ifEmpty { "idle" } else "offline",
                        ip = ips(it).firstOrNull().orEmpty(),
                        dns = it.dnsName.orEmpty().trimEnd('.'),
                        os = it.os.orEmpty().lowercase(),
                    )
                }
            val state = st.backendState.orEmpty()
            // Whoever reads the state tells what this device is called (and a rename is seen)
            if (state == "Running") runCatching { DeviceName.seen(Hub.context, self?.dnsName.orEmpty()) }
            return Tailscale(
                state = state,
                stateText = st.stateText.orEmpty().ifEmpty { state },
                network = st.networkName.orEmpty(),
                selfName = self?.hostName.orEmpty(),
                selfIps = self?.let { ips(it) }.orEmpty(),
                selfDns = self?.dnsName.orEmpty().trimEnd('.'),
                authUrl = st.authURL.orEmpty(),
                health = health,
                peers = peers,
            )
        } catch (t: Throwable) {
            close()
            return Tailscale(
                "", "", "", "", emptyList(), "", emptyList(), emptyList(),
                error = t.message?.take(120) ?: t.javaClass.simpleName,
            )
        }
    }

    /** This node and the others, with the user of each (for mouse and keyboard sharing). Null: not said now. */
    fun nodes(): Pair<ShareNodes.Raw, List<ShareNodes.Raw>>? = runCatching {
        val st = ensureClient().getTailscaleStatus(ConfigBuilder.TAG_TS)
        val self = st?.self
        if (st == null || self == null || st.backendState.orEmpty() != "Running") return@runCatching null
        fun raw(peer: TailscalePeer, login: String) =
            ShareNodes.Raw(peer.stableID.orEmpty(), peer.dnsName.orEmpty(), ips(peer), login, peer.shareeNode)
        val others = mutableListOf<ShareNodes.Raw>()
        val groups = st.userGroups()
        while (groups != null && groups.hasNext()) {
            val group = groups.next()
            val peers = group.peers()
            while (peers != null && peers.hasNext()) others.add(raw(peers.next(), group.loginName.orEmpty()))
        }
        raw(self, "") to others.filter { it.id != self.stableID }
    }.onFailure { close() }.getOrNull()

    /** Only meaningful while the core runs. */
    fun status(o: TunnelOptions): Status {
        val ts = tailscale()
        val tailnetIps = ts.selfIps + ts.peers.map { it.ip }.filter { it.isNotEmpty() }
        val uptime = TunnelService.uptimeMs()
        val checks = runCatching { Checks.run(Hub.context, o, tailnetIps, ts.running, uptime) }
            .getOrElse { listOf(Checks.Item(Checks.Level.WARN, "確認に失敗しました: ${it.javaClass.simpleName}: ${it.message}")) }
        val settling = uptime < Checks.SETTLE_MS && checks.any { it.level != Checks.Level.OK }
        return Status(ts, checks, settling)
    }

    /** Returns the public IP through the local proxy (which proves proxy, exit and internet at once) and directly. */
    fun testInternet(o: TunnelOptions): Pair<String, String> {
        fun fetch(proxy: Proxy?): String = try {
            val url = URL("https://api.ipify.org")
            val conn = (if (proxy != null) url.openConnection(proxy) else url.openConnection()) as HttpURLConnection
            conn.connectTimeout = 6000
            conn.readTimeout = 6000
            conn.inputStream.bufferedReader().use { it.readText().trim() }
        } catch (t: Throwable) {
            "failed (${t.javaClass.simpleName}: ${t.message?.take(60)})"
        }

        val viaProxy = fetch(Proxy(Proxy.Type.SOCKS, InetSocketAddress("127.0.0.1", o.proxyPort)))
        val direct = fetch(null)
        return viaProxy to direct
    }

    private fun ips(peer: TailscalePeer): List<String> {
        val out = mutableListOf<String>()
        val it = peer.tailscaleIPs() ?: return out
        while (it.hasNext()) out.add(it.next())
        return out.filter { !it.contains(':') } + out.filter { it.contains(':') }
    }
}
