package dev.pinohub.hub.tunnel

import android.content.Context
import android.net.NetworkCapabilities
import android.os.PowerManager
import android.provider.Settings as AndroidSettings
import dev.pinohub.hub.Companions
import dev.pinohub.hub.Hub
import java.io.File
import java.io.InputStream
import java.io.RandomAccessFile
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.text.SimpleDateFormat
import java.util.Locale

/**
 * "What is wrong and where do I fix it": one item per link of the chain
 *
 *   app -> AdGuard (VPN) -> outbound proxy 127.0.0.1:<port> (pinohub) -> tailnet / AdGuard VPN SOCKS5
 *
 * Everything here works without Shizuku or root: it only looks at what any app may look at.
 * The texts are shown to the user (Japanese). All calls block: run them off the main thread.
 */
object Checks {

    enum class Level(val code: String) { OK("ok"), WARN("warn"), BAD("bad") }

    /** [action]: a button the app offers for this problem (HubPlugin.runAction). */
    data class Item(
        val level: Level,
        val what: String,
        val fix: String = "",
        val action: String = "",
        val actionLabel: String = "",
    )

    // The exit probe talks to AdGuard VPN: do not repeat it on every refresh.
    @Volatile
    private var exitCache: Pair<Long, Item>? = null

    /**
     * @param tailnetIps the tailnet addresses this device knows (self and peers); may be empty.
     * @param tailscaleRunning whether the Tailscale endpoint reports `Running`.
     */
    fun run(ctx: Context, o: TunnelOptions, tailnetIps: List<String>, tailscaleRunning: Boolean): List<Item> {
        val out = mutableListOf<Item>()
        val cm = Hub.connectivity

        // 0. The apps the chain needs, and the one that fights for the VPN slot.
        if (!Companions.installed(ctx, Companions.ADGUARD)) {
            out += Item(
                Level.BAD, "AdGuard がインストールされていません",
                action = "adguard_download", actionLabel = "入手先を開く",
            )
        }
        if (o.exitEnabled && !Companions.installed(ctx, Companions.ADGUARD_VPN)) {
            out += Item(
                Level.BAD, "AdGuard VPN がインストールされていません",
                "使用しない場合は、設定で出口を無効にしてください",
                action = "adguard_vpn_download", actionLabel = "入手先を開く",
            )
        }
        if (Companions.installed(ctx, Companions.TAILSCALE)) {
            out += Item(
                Level.WARN, "Tailscale 公式アプリがインストールされています",
                "不要です（VPN 枠を使用すると、AdGuard が動作できません）",
            )
        }

        // 1. Is pinohub's own traffic inside a VPN? Then Tailscale/DERP traffic would loop into AdGuard.
        val active = cm.activeNetwork
        val activeCaps = active?.let { cm.getNetworkCapabilities(it) }
        if (activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) {
            out += Item(
                Level.BAD, "pinohub が AdGuard から除外されていません",
                "AdGuard → フィルタリング → ネットワーク → アプリ",
            )
        }

        // 2. Is a VPN (AdGuard) up at all, and does it route the tailnet?
        @Suppress("DEPRECATION")
        val vpns = cm.allNetworks.filter {
            cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
        }
        if (vpns.isEmpty()) {
            out += Item(
                Level.WARN, "AdGuard が動作していません",
                action = "adguard_start", actionLabel = "AdGuard を起動",
            )
        } else {
            val routes = vpns.flatMap { cm.getLinkProperties(it)?.routes.orEmpty() }
            val probe = tailnetIps.filter { !it.contains(':') }.ifEmpty { listOf("100.100.100.100", "100.64.0.1") }
            val missed = probe.filter { ip ->
                val addr = runCatching { InetAddress.getByName(ip) }.getOrNull()
                addr != null && routes.none { it.matches(addr) }
            }
            if (missed.isEmpty()) {
                out += Item(Level.OK, "AdGuard が tailnet を通しています")
            } else {
                val list = missed.take(3).joinToString() + if (missed.size > 3) "…" else ""
                out += Item(
                    Level.BAD, "AdGuard が tailnet を通していません（$list）",
                    "AdGuard → 低レベル設定 →「VPN から除外する IPv4 の範囲」から 100.64.0.0/10 を消す",
                )
            }
        }

        // 3. Does anything from AdGuard actually arrive at the local proxy?
        val (recent, total) = trafficFromOthers(ctx) // total: since the service started
        if (recent > 0) {
            out += Item(Level.OK, "プロキシに届いています（5 分で $recent 件）")
        } else if (vpns.isNotEmpty()) {
            out += Item(
                if (total > 0) Level.WARN else Level.BAD,
                if (total > 0) {
                    "5 分間、プロキシに何も届いていません"
                } else {
                    "プロキシに何も届いていません"
                },
                "AdGuard のプロキシ: SOCKS5 127.0.0.1:${o.proxyPort}",
                action = "adguard_proxy", actionLabel = "設定する",
            )
        }

        // 4. The exit (AdGuard VPN's SOCKS5 mode).
        if (o.exitEnabled) out += exit(o)

        // 5. Tailscale itself (details are in the Tailscale block).
        if (!tailscaleRunning) {
            out += Item(
                Level.BAD, "tailnet に接続されていません",
            )
        }

        // 6. Things that silently break a background service.
        val always = runCatching {
            AndroidSettings.Secure.getString(ctx.contentResolver, "always_on_vpn_app")
        }.getOrNull()
        if (!always.isNullOrEmpty() && always != Companions.ADGUARD) {
            out += Item(
                Level.WARN, "VPN の常時接続が $always です",
                "無効にしないと AdGuard が起動しません",
            )
        }
        val pm = ctx.getSystemService(PowerManager::class.java)
        if (pm != null && !pm.isIgnoringBatteryOptimizations(ctx.packageName)) {
            out += Item(
                Level.WARN, "電池の最適化がオンです",
                action = "battery", actionLabel = "許可する",
            )
        }
        return out
    }

    // ---- exit probe: a real SOCKS5 greeting (and RFC 1929 login), without opening a tunnel ----

    private fun exit(o: TunnelOptions): Item {
        val now = System.currentTimeMillis()
        exitCache?.let { if (now - it.first < 15_000) return it.second }
        val item = probeExit(o)
        exitCache = now to item
        return item
    }

    /** Forget the cached probe (after the settings changed). */
    fun forgetExit() {
        exitCache = null
    }

    private fun probeExit(o: TunnelOptions): Item {
        val where = "${o.exitHost}:${o.exitPort}"
        val sock = Socket()
        try {
            try {
                sock.connect(InetSocketAddress(o.exitHost, o.exitPort), 800)
            } catch (_: Throwable) {
                return Item(
                    Level.BAD, "AdGuard VPN（$where）が停止しています",
                    "VPN モードを SOCKS5 にして接続する",
                    action = "vpn_connect", actionLabel = "接続",
                )
            }
            sock.soTimeout = 1500
            val output = sock.getOutputStream()
            val input = sock.getInputStream()
            val auth = o.exitUser.isNotEmpty()
            output.write(if (auth) byteArrayOf(5, 2, 0, 2) else byteArrayOf(5, 1, 0))
            output.flush()
            val greet = ByteArray(2)
            if (input.readFully(greet) < 2 || greet[0].toInt() != 5) {
                return Item(Level.BAD, "$where が SOCKS5 ではありません", "ポートがほかのアプリと重なっていませんか")
            }
            when (greet[1].toInt() and 0xff) {
                0xff -> return Item(
                    Level.BAD, "AdGuard VPN のユーザー名とパスワードが必要です",
                    action = "settings_tunnel", actionLabel = "設定する",
                )
                0 -> return Item(Level.OK, "AdGuard VPN に接続できます")
                2 -> {
                    val u = o.exitUser.toByteArray()
                    val p = o.exitPassword.toByteArray()
                    output.write(byteArrayOf(1, u.size.toByte()) + u + byteArrayOf(p.size.toByte()) + p)
                    output.flush()
                    val r = ByteArray(2)
                    return if (input.readFully(r) == 2 && r[1].toInt() == 0) {
                        Item(Level.OK, "AdGuard VPN に接続できます")
                    } else {
                        Item(
                            Level.BAD, "AdGuard VPN のユーザー名かパスワードが違います",
                            action = "settings_tunnel", actionLabel = "設定する",
                        )
                    }
                }
            }
            return Item(Level.WARN, "AdGuard VPN の認証方式に対応していません")
        } catch (t: Throwable) {
            return Item(Level.WARN, "AdGuard VPN を確認できません（${t.javaClass.simpleName}）")
        } finally {
            runCatching { sock.close() }
        }
    }

    private fun InputStream.readFully(buf: ByteArray): Int {
        var n = 0
        while (n < buf.size) {
            val r = read(buf, n, buf.size - n)
            if (r < 0) break
            n += r
        }
        return n
    }

    // ---- connections other apps sent through the proxy (from the core log) ----

    /** Counts inbound connections of this run, ignoring our own internet test (api.ipify.org). */
    private fun trafficFromOthers(ctx: Context): Pair<Int, Int> {
        val f: File = TunnelPaths(ctx.filesDir).log
        if (!f.exists()) return 0 to 0
        val text = runCatching {
            RandomAccessFile(f, "r").use { raf ->
                val len = raf.length()
                val take = minOf(len, 512L * 1024).toInt()
                raf.seek(len - take)
                ByteArray(take).also { raf.readFully(it) }.toString(Charsets.UTF_8)
            }
        }.getOrDefault("")
        return countInbound(text, System.currentTimeMillis() - 5 * 60_000)
    }

    /** (connections since [sinceMillis], all connections) in a core log. */
    fun countInbound(log: String, sinceMillis: Long): Pair<Int, Int> {
        val fmt = SimpleDateFormat("Z yyyy-MM-dd HH:mm:ss", Locale.US)
        var total = 0
        var recent = 0
        for (line in log.lineSequence()) {
            if (!line.contains("inbound/mixed[${ConfigBuilder.TAG_IN}]: inbound ")) continue
            if (!line.contains(" connection to ")) continue
            if (line.contains("api.ipify.org")) continue
            total++
            // Line format: "+0900 2026-12-09 22:42:29 INFO ..."
            val t = runCatching { fmt.parse(line.substring(0, 25))?.time }.getOrNull() ?: continue
            if (t >= sinceMillis) recent++
        }
        return recent to total
    }
}
