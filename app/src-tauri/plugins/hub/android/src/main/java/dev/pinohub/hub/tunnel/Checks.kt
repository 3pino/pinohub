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
                Level.BAD, "AdGuard が入っていません",
                "AdGuard（広告ブロック）の VPN から、pinohub のプロキシにつなぎます",
                action = "adguard_download", actionLabel = "入手先を開く",
            )
        }
        if (o.exitEnabled && !Companions.installed(ctx, Companions.ADGUARD_VPN)) {
            out += Item(
                Level.BAD, "AdGuard VPN が入っていません",
                "tailnet 以外の通信の出口に使います。使わないなら、設定で「出口」を切ってください",
                action = "adguard_vpn_download", actionLabel = "入手先を開く",
            )
        }
        if (Companions.installed(ctx, Companions.TAILSCALE)) {
            out += Item(
                Level.WARN, "Tailscale の公式アプリが入っています",
                "pinohub が tailnet につなぐので、公式アプリは要りません。公式アプリが VPN の枠を取ると、AdGuard が動けません",
            )
        }

        // 1. Is pinohub's own traffic inside a VPN? Then Tailscale/DERP traffic would loop into AdGuard.
        val active = cm.activeNetwork
        val activeCaps = active?.let { cm.getNetworkCapabilities(it) }
        if (activeCaps?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true) {
            out += Item(
                Level.BAD, "pinohub 自身の通信が VPN を通っています（除外されていません）",
                "AdGuard → 設定 → フィルタリング → ネットワーク → アプリ: pinohub を除外する",
            )
        }

        // 2. Is a VPN (AdGuard) up at all, and does it route the tailnet?
        @Suppress("DEPRECATION")
        val vpns = cm.allNetworks.filter {
            cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
        }
        if (vpns.isEmpty()) {
            out += Item(
                Level.WARN, "VPN が動いていないので、ほかのアプリの通信は pinohub に届きません",
                "AdGuard の保護をオンにする。始まらないときは、ほかの VPN アプリが枠を取っているか、「常時接続」になっています",
                action = "adguard_start", actionLabel = "AdGuard を始める",
            )
        } else {
            val routes = vpns.flatMap { cm.getLinkProperties(it)?.routes.orEmpty() }
            val probe = tailnetIps.filter { !it.contains(':') }.ifEmpty { listOf("100.100.100.100", "100.64.0.1") }
            val missed = probe.filter { ip ->
                val addr = runCatching { InetAddress.getByName(ip) }.getOrNull()
                addr != null && routes.none { it.matches(addr) }
            }
            if (missed.isEmpty()) {
                out += Item(Level.OK, "AdGuard の VPN が tailnet（100.64.0.0/10）を通しています")
            } else {
                val list = missed.take(3).joinToString() + if (missed.size > 3) "…" else ""
                out += Item(
                    Level.BAD, "VPN が tailnet のアドレスを通していません（$list）",
                    "AdGuard → 設定 → 高度な設定 → 低レベル設定 →「VPN から除外する IPv4 の範囲」から 100.64.0.0/10 を消し、保護を入れ直す",
                )
            }
        }

        // 3. Does anything from AdGuard actually arrive at the local proxy?
        val (recent, total) = trafficFromOthers(ctx)
        if (recent > 0) {
            out += Item(Level.OK, "AdGuard からの通信が届いています（直近 5 分で $recent 件）")
        } else if (vpns.isNotEmpty()) {
            out += Item(
                if (total > 0) Level.WARN else Level.BAD,
                if (total > 0) {
                    "直近 5 分は、プロキシに通信が届いていません（それ以前に $total 件。使っていないだけかもしれません）"
                } else {
                    "AdGuard は動いていますが、プロキシ 127.0.0.1:${o.proxyPort} に何も届いていません"
                },
                "AdGuard → 設定 → フィルタリング → ネットワーク → プロキシ: SOCKS5 127.0.0.1:${o.proxyPort} を足して既定にし、プロキシをオンにする",
                action = "adguard_proxy", actionLabel = "AdGuard のプロキシを pinohub にする",
            )
        }

        // 4. The exit (AdGuard VPN's SOCKS5 mode).
        if (o.exitEnabled) out += exit(o)

        // 5. Tailscale itself (details are in the Tailscale block).
        if (!tailscaleRunning) {
            out += Item(
                Level.BAD, "tailnet につながっていません",
                "認証キー（設定）を確かめるか、「ログインのリンクを開く」が出ていれば開く。詳しくはレポートに",
            )
        }

        // 6. Things that silently break a background service.
        val always = runCatching {
            AndroidSettings.Secure.getString(ctx.contentResolver, "always_on_vpn_app")
        }.getOrNull()
        if (!always.isNullOrEmpty() && always != Companions.ADGUARD) {
            out += Item(
                Level.WARN, "「VPN の常時接続」が $always になっています（AdGuard ではない）",
                "Android の設定 → ネットワーク → VPN: そのアプリの常時接続を切る。そうしないと AdGuard が始まりません",
            )
        }
        val pm = ctx.getSystemService(PowerManager::class.java)
        if (pm != null && !pm.isIgnoringBatteryOptimizations(ctx.packageName)) {
            out += Item(
                Level.WARN, "pinohub の電池の最適化がオンです（画面を消している間に tailnet が切れることがあります）",
                "Android の設定 → アプリ → pinohub → 電池 →「制限なし」",
                action = "battery", actionLabel = "裏での動作を許可する",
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
                    Level.BAD, "AdGuard VPN の SOCKS5（$where）が待ち受けていません",
                    "AdGuard VPN → 設定 → 高度な設定 → VPN モード: SOCKS5 にして、接続する",
                    action = "vpn_connect", actionLabel = "AdGuard VPN をつなぐ",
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
                return Item(Level.BAD, "$where が SOCKS5 として応えません", "ほかのアプリがこのポートを使っていませんか")
            }
            when (greet[1].toInt() and 0xff) {
                0xff -> return Item(
                    Level.BAD, "AdGuard VPN の SOCKS5（$where）が、ユーザー名とパスワードを求めています",
                    "AdGuard VPN の SOCKS5 の設定にあるものを、pinohub の設定（出口のユーザー名・パスワード）に入れる",
                )
                0 -> return Item(Level.OK, "AdGuard VPN の SOCKS5（$where）が動いています")
                2 -> {
                    val u = o.exitUser.toByteArray()
                    val p = o.exitPassword.toByteArray()
                    output.write(byteArrayOf(1, u.size.toByte()) + u + byteArrayOf(p.size.toByte()) + p)
                    output.flush()
                    val r = ByteArray(2)
                    return if (input.readFully(r) == 2 && r[1].toInt() == 0) {
                        Item(Level.OK, "AdGuard VPN の SOCKS5（$where）が動いています（ログインできました）")
                    } else {
                        Item(
                            Level.BAD, "AdGuard VPN の SOCKS5（$where）が、ユーザー名・パスワードを受け付けません",
                            "AdGuard VPN に出ているとおりに、入れ直す",
                        )
                    }
                }
            }
            return Item(Level.WARN, "AdGuard VPN の SOCKS5（$where）が、対応していない認証の方式を求めています")
        } catch (t: Throwable) {
            return Item(Level.WARN, "AdGuard VPN の SOCKS5（$where）を確かめられませんでした（${t.javaClass.simpleName}）")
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
