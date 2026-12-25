package dev.pinohub.hub.tunnel

import android.content.Context
import android.net.NetworkCapabilities
import android.os.PowerManager
import android.provider.Settings as AndroidSettings
import dev.pinohub.hub.Companions
import dev.pinohub.hub.Hub
import dev.threepino.shizuku.ShizukuShell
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
 *   app -> pinohub (VPN, without AdGuard) -> tailnet / AdGuard VPN SOCKS5 / direct
 *
 * Only what any app may look at, plus the always-on VPN setting through Shizuku when it is
 * available. AdGuard's own settings (its proxy, HTTPS filtering) cannot be read: the proxy is
 * judged by the traffic that arrives. The texts are shown to the user (Japanese). All calls
 * block: run them off the main thread.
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

    /** Right after a start, problems are expected for a while (tailnet login, the first traffic). */
    const val SETTLE_MS = 15_000L

    // The exit probe talks to AdGuard VPN: do not repeat it on every refresh.
    @Volatile
    private var exitCache: Pair<Long, Item>? = null

    @Volatile
    private var alwaysOnCache: Pair<Long, String?>? = null

    /**
     * @param tailnetIps the tailnet addresses this device knows (self and peers); may be empty.
     * @param tailscaleRunning whether the Tailscale endpoint reports `Running`.
     * @param uptimeMs how long the service has been running.
     * @param o the options the core runs with (AdGuard / AdGuard VPN left out when not installed).
     */
    fun run(ctx: Context, o: TunnelOptions, tailnetIps: List<String>, tailscaleRunning: Boolean, uptimeMs: Long): List<Item> {
        val out = mutableListOf<Item>()

        // 0. The app that fights for the VPN slot.
        if (Companions.installed(ctx, Companions.TAILSCALE)) {
            out += Item(
                Level.WARN, "Tailscale 公式アプリがインストールされています",
                "不要です（VPN を使用すると、Pinohub と AdGuard が起動できません）",
            )
        }
        out += if (o.ownVpn) ownVpn(ctx, o, tailnetIps, uptimeMs) else viaAdguard(ctx, o, tailnetIps, uptimeMs)

        // Tailscale itself (details and the login button are in the tailnet block).
        if (!tailscaleRunning) out += Item(Level.BAD, "tailnet に接続されていません")

        // Things that silently break a background service.
        val pm = ctx.getSystemService(PowerManager::class.java)
        if (pm != null && !pm.isIgnoringBatteryOptimizations(ctx.packageName)) {
            out += Item(
                Level.WARN, "電池の最適化がオンです",
                action = "battery", actionLabel = "オフ",
            )
        }
        return out
    }

    private fun vpnNetworks(): List<android.net.Network> {
        val cm = Hub.connectivity
        @Suppress("DEPRECATION")
        return cm.allNetworks.filter {
            cm.getNetworkCapabilities(it)?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
        }
    }

    /** The tailnet addresses (IPv4) that no VPN route covers. */
    private fun tailnetMissed(vpns: List<android.net.Network>, tailnetIps: List<String>): List<String> {
        val routes = vpns.flatMap { Hub.connectivity.getLinkProperties(it)?.routes.orEmpty() }
        val probe = tailnetIps.filter { !it.contains(':') }.ifEmpty { listOf("100.100.100.100", "100.64.0.1") }
        return probe.filter { ip ->
            val addr = runCatching { InetAddress.getByName(ip) }.getOrNull()
            addr != null && routes.none { it.matches(addr) }
        }
    }

    /** pinohub is the VPN (no AdGuard): its own routes, and the exit. */
    private fun ownVpn(ctx: Context, o: TunnelOptions, tailnetIps: List<String>, uptimeMs: Long): List<Item> {
        val out = mutableListOf<Item>()
        val vpns = vpnNetworks()
        val always = alwaysOnVpn(ctx)?.takeIf { it != ctx.packageName }
        if (vpns.isEmpty()) {
            out += Item(
                Level.BAD, "Pinohub の VPN が停止しています",
                if (always != null) "VPN の常時接続が ${appLabel(ctx, always)} になっています" else "",
                action = "vpn_settings", actionLabel = "VPN の設定",
            )
        } else if (tailnetMissed(vpns, tailnetIps).isEmpty()) {
            out += Item(Level.OK, "tailnet への通信が Pinohub を経由しています")
        } else if (uptimeMs >= SETTLE_MS) {
            out += Item(Level.BAD, "tailnet への通信が Pinohub を経由していません", action = "vpn_settings", actionLabel = "VPN の設定")
        }
        if (always != null && vpns.isNotEmpty()) {
            out += Item(
                Level.WARN, "VPN の常時接続が ${appLabel(ctx, always)} になっています",
                "再起動のあと、Pinohub が起動できません",
                action = "vpn_settings", actionLabel = "VPN の設定",
            )
        }
        if (o.exitEnabled) out += exit(o)
        return out
    }

    /** AdGuard is the VPN and sends everything to pinohub's proxy. */
    private fun viaAdguard(ctx: Context, o: TunnelOptions, tailnetIps: List<String>, uptimeMs: Long): List<Item> {
        val out = mutableListOf<Item>()
        val cm = Hub.connectivity

        // What can be seen of the chain; the items follow.
        // Is pinohub's own traffic inside a VPN? Then Tailscale/DERP traffic would loop into AdGuard.
        val ownInVpn = cm.activeNetwork?.let { cm.getNetworkCapabilities(it) }
            ?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
        val vpns = vpnNetworks()
        val missed = tailnetMissed(vpns, tailnetIps)
        // Anything from AdGuard at the local proxy? (AdGuard's proxy setting itself cannot be read.)
        val (recent, total) = trafficFromOthers(ctx) // total: since the service started
        val arrives = recent > 0 || total > 0
        val exitItem = if (o.exitEnabled) exit(o) else null
        val always = alwaysOnVpn(ctx)?.takeIf { it != Companions.ADGUARD }

        // AdGuard VPN in VPN mode: it is AdGuard's outbound proxy itself (or holds the VPN), its
        // SOCKS5 is closed and nothing comes to pinohub. The other items would only be noise then.
        val vpnMode = exitItem != null && exitItem.action == "vpn_connect" && vpns.isNotEmpty() && !arrives &&
            (uptimeMs >= SETTLE_MS || ownInVpn || missed.isNotEmpty())
        if (vpnMode) {
            out += Item(
                Level.BAD, "AdGuard VPN の動作モードが SOCKS5 ではありません",
                SOCKS_PATH,
                action = "adguard_vpn_open", actionLabel = "開く",
            )
        }

        // 1. pinohub outside AdGuard.
        if (ownInVpn && !vpnMode) {
            out += Item(
                Level.BAD, "Pinohub の通信が VPN を経由しています",
                "AdGuard → アプリの管理 → Pinohub をオフにする",
                action = "adguard_open", actionLabel = "開く",
            )
        }

        // 2. Is a VPN (AdGuard) up at all, and does it route the tailnet?
        if (vpns.isEmpty()) {
            out += if (always != null) {
                Item(
                    Level.BAD, "AdGuard が停止しています",
                    "VPN の常時接続が ${appLabel(ctx, always)} になっているため、起動できません",
                    action = "vpn_settings", actionLabel = "VPN の設定",
                )
            } else {
                Item(Level.BAD, "AdGuard が停止しています", action = "adguard_start", actionLabel = "起動")
            }
        } else {
            if (vpnMode) {
                // Reported above.
            } else if (missed.isEmpty()) {
                out += Item(Level.OK, "AdGuard が tailnet への通信を Pinohub に渡しています")
            } else {
                out += Item(
                    Level.BAD, "AdGuard が tailnet のアドレスを対象外にしています",
                    "AdGuard → 設定 → 一般設定 → 詳細設定 → ローレベル設定 →「フィルタリング対象外の IPv4 範囲」から 100.64.0.0/10 を削除",
                    action = "adguard_open", actionLabel = "開く",
                )
            }
            if (always != null) {
                out += Item(
                    Level.WARN, "VPN の常時接続が ${appLabel(ctx, always)} になっています",
                    "再起動のあと、AdGuard が起動できません",
                    action = "vpn_settings", actionLabel = "VPN の設定",
                )
            }
        }

        // 3. Does anything from AdGuard actually arrive at the local proxy?
        if (arrives) {
            out += Item(Level.OK, "AdGuard の通信が Pinohub を経由しています")
        } else if (vpns.isNotEmpty() && uptimeMs >= SETTLE_MS && !vpnMode) {
            out += Item(
                Level.BAD, "AdGuard の通信が Pinohub を経由していません",
                "AdGuard → 設定 → フィルタリング → ネットワーク → プロキシ → プロキシサーバー: SOCKS5 127.0.0.1:${o.proxyPort}",
                action = "adguard_proxy", actionLabel = "設定する",
            )
        }

        // 4. The exit (AdGuard VPN's SOCKS5 mode).
        if (exitItem != null && !vpnMode) out += exitItem
        return out
    }

    /**
     * The app set as always-on VPN, or null. Apps may not read this setting on recent Android;
     * the shell may, so Shizuku is asked when it is available. Cached for 30 s.
     */
    fun alwaysOnVpn(ctx: Context): String? {
        val now = System.currentTimeMillis()
        alwaysOnCache?.let { if (now - it.first < 30_000) return it.second }
        val direct = runCatching { AndroidSettings.Secure.getString(ctx.contentResolver, "always_on_vpn_app") }.getOrNull()
        val value = direct?.takeIf { it.isNotEmpty() } ?: runCatching {
            if (ShizukuShell.state(ctx) != ShizukuShell.State.READY) return@runCatching null
            val r = ShizukuShell.exec(listOf("settings", "get", "secure", "always_on_vpn_app"), timeoutSeconds = 5)
            r.output.trim().takeIf { r.ok && it.isNotEmpty() && it != "null" }
        }.getOrNull()
        alwaysOnCache = now to value
        return value
    }

    fun appLabel(ctx: Context, pkg: String): String = runCatching {
        val pm = ctx.packageManager
        @Suppress("DEPRECATION")
        pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0)).toString()
    }.getOrDefault(pkg)

    // ---- exit probe: a real SOCKS5 greeting (and RFC 1929 login), without opening a tunnel ----

    private fun exit(o: TunnelOptions): Item {
        val now = System.currentTimeMillis()
        exitCache?.let { if (now - it.first < 15_000) return it.second }
        val item = probeExit(o)
        exitCache = now to item
        return item
    }

    /** Forget the cached probes (after the settings changed). */
    fun forgetExit() {
        exitCache = null
        alwaysOnCache = null
    }

    const val SOCKS_PATH = "AdGuard VPN → 設定 → 一般設定 → 詳細設定 → 動作モード → SOCKS5"

    /** AdGuard VPN's SOCKS5 as [o] reaches it, now (the setup screen; no cache). */
    fun probeExit(o: TunnelOptions): Item {
        val where = "${o.exitHost}:${o.exitPort}"
        val sock = Socket()
        try {
            try {
                sock.connect(InetSocketAddress(o.exitHost, o.exitPort), 800)
            } catch (_: Throwable) {
                return Item(
                    Level.BAD, "AdGuard VPN の SOCKS5（$where）が開いていません",
                    "$SOCKS_PATH にし、AdGuard VPN のホームで「接続する」",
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
                return Item(Level.BAD, "$where が SOCKS5 ではありません", "ポートが他のアプリと重なっていませんか")
            }
            when (greet[1].toInt() and 0xff) {
                0xff -> return Item(
                    Level.BAD, "AdGuard VPN のユーザー名とパスワードが必要です",
                    "$SOCKS_PATH に表示されます",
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
                            "$SOCKS_PATH に表示されます",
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

    /** Counts inbound connections of this run, ignoring our own checks (the external IP and the connection test). */
    private fun trafficFromOthers(ctx: Context): Pair<Int, Int> {
        val f: File = TunnelPaths.of(ctx.filesDir).log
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
