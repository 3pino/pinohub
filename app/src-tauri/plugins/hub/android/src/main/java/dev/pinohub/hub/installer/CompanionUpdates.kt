package dev.pinohub.hub.installer

import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.pinohub.hub.tunnel.Automation
import dev.pinohub.hub.tunnel.Checks
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.shizuku.ShizukuShell
import org.json.JSONObject
import java.io.DataInputStream
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.Socket
import java.net.URL
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutorService

/**
 * Updates of the companion apps (Shizuku, AdGuard, AdGuard VPN) from their vendors' own distribution, for their rows on
 * the apps screen (development/installer.md). Only an installed app with the pinned signer is offered one. All calls
 * block.
 */
object CompanionUpdates {
    private const val TAG = "CompanionUpdates"
    /** AdGuard's protection takes about 30 seconds to come back when the device is offline. */
    private const val RECONNECT_WAIT_S = 35
    private const val ASKED_WAIT_S = 15
    private const val MAX_REDIRECTS = 5
    private val NUMBERS = Regex("^\\d+(\\.\\d+)*")

    private class Installed(val version: String, val code: Long)

    /** What each link served last, by its ETag: while the file stays the same, a check costs one request. */
    private val seen = ConcurrentHashMap<String, Pair<String, ApkManifest.Info>>()

    /**
     * The apps screen's rows of the installed companions, as the catalog's (`companion: true`). With [checkLatest],
     * `latest` is the newer version the source offers, and null when there is none.
     */
    fun rows(ctx: Context, checkLatest: Boolean, lookups: ExecutorService): List<JSONObject> =
        Companions.UPDATABLE
            .mapNotNull { app -> installed(ctx, app)?.let { app to it } }
            .map { (app, installed) ->
                val found = if (checkLatest) {
                    lookups.submit<Result<String?>> {
                        runCatching { newer(app, installed) }
                            .onFailure { AppLog.w(TAG, "check ${app.id}: ${it.message}") }
                    }
                } else {
                    null
                }
                Triple(app, installed, found)
            }
            .map { (app, installed, found) -> row(app, installed, found?.get()) }

    /** Updates one companion. Answers as [ScreenInstall.install]: `{ ok, version }` or `{ ok: false, code, message }`. */
    fun install(ctx: Context, app: Companions.Updatable): JSONObject {
        // Listed with the installs under way: pinohub's own update waits for it
        if (!InstallJobs.begin(app.id)) return failure("busy", "このアプリのインストールを実行中です")
        return try {
            Installer.requireShizuku(ctx)
            // The folder of the setup's install too: only one of the two runs at a time
            val version = InstallJobs.withDir("apks/companion-${app.id}") { update(ctx, app) }
            JSONObject().put("ok", true).put("version", version)
        } catch (f: Installer.Failure) {
            AppLog.w(TAG, "update ${app.id} failed: ${f.code}: ${f.message}")
            failure(f.code, f.message ?: f.code)
        } finally {
            Checks.forgetExit()
            InstallJobs.end(app.id)
        }
    }

    /** Shizuku's version names carry the build (`13.6.0.r1086.2650830c`); its releases are tagged with the numbers. */
    fun numbers(version: String): String = NUMBERS.find(version)?.value ?: version

    /** The address of the only `-release.apk` of GitHub's answer for a release, on [repo] itself. */
    fun releaseApk(repo: String, json: String): String? {
        val assets = JSONObject(json).getJSONArray("assets")
        return (0 until assets.length())
            .map { assets.getJSONObject(it) }
            .filter { it.getString("name").endsWith("-release.apk") }
            .map { it.getString("browser_download_url") }
            .singleOrNull { it.startsWith("https://github.com/$repo/releases/download/") }
    }

    private fun update(ctx: Context, app: Companions.Updatable): String {
        val before = installed(ctx, app)
            ?: throw Installer.Failure("installed_other_signer", "the installed ${app.pkg} has another signer")
        val dir = File(ctx.noBackupFilesDir, "apks/companion-${app.id}").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() }
        val apk = File(dir, "${app.id}.apk")
        try {
            download(app, apk)
            val info = Installer.verify(ctx, app.pkg, app.certSha256, apk, null)
            // Updated meanwhile (the apps also update themselves): nothing to install
            if (info.versionCode <= before.code) return shown(app, before.version)
            var reconnect = {}
            // Replacing a VPN app cuts the network: not while others download
            if (app.pkg == Companions.ADGUARD || app.pkg == Companions.ADGUARD_VPN) awaitOtherDownloads(app.id)
            InstallJobs.withInstallLock(onWait = { InstallJobs.setPhase(app.id, InstallJobs.WAITING) }) {
                Installer.requireShizuku(ctx)
                // Once more, now that it is this file's turn
                Installer.verify(ctx, app.pkg, app.certSha256, apk, null)
                reconnect = reconnectAfter(ctx, app.pkg)
                InstallJobs.setPhase(app.id, InstallJobs.INSTALLING)
                AppLog.i(TAG, "installing ${app.id} ${info.versionName}")
                // All of the file is with Android before it replaces anything: a cut leaves the installed one
                Installer.pmInstall(ctx, apk)
                AppLog.i(TAG, "installed ${app.id} ${info.versionName}")
            }
            reconnect()
            return shown(app, info.versionName)
        } finally {
            apk.delete()
        }
    }

    private fun download(app: Companions.Updatable, apk: File) {
        val progress = object : Installer.Progress {}
        when (val source = app.source) {
            is Companions.Source.Link -> Installer.download(source.url, apk, progress) { it in source.hosts }
            is Companions.Source.Releases -> Installer.download(asset(source.repo), apk, progress) {
                it == "github.com" || it.endsWith(".githubusercontent.com")
            }
        }
    }

    /** The APK of the latest release. Its name carries the build number, so GitHub is asked for the files. */
    private fun asset(repo: String): String = try {
        val latest = Installer.latestRelease(repo) ?: throw Installer.Failure("no_release", "no release in $repo")
        val conn = open(URL("https://api.github.com/repos/$repo/releases/tags/${latest.tag}"))
        try {
            val code = conn.responseCode
            if (code != 200) throw Installer.Failure("download_failed", "HTTP $code from api.github.com")
            releaseApk(repo, conn.inputStream.use { it.readBytes() }.toString(Charsets.UTF_8))
                ?: throw Installer.Failure("no_release", "no APK in ${latest.tag} of $repo")
        } finally {
            conn.disconnect()
        }
    } catch (e: IOException) {
        throw Installer.Failure("download_failed", e.message ?: e.javaClass.simpleName)
    }

    /** The installed app, when it is the vendor's own (the pinned signer); else null. */
    private fun installed(ctx: Context, app: Companions.Updatable): Installed? =
        ApkCheck.installed(ctx, app.pkg)
            ?.takeIf { app.certSha256 in it.certs }
            ?.let { Installed(it.versionName, it.versionCode) }

    /** The version the source has, when it is newer than the installed one. */
    private fun newer(app: Companions.Updatable, installed: Installed): String? = when (val source = app.source) {
        is Companions.Source.Releases -> Installer.latestRelease(source.repo)?.version
            ?.takeIf { Catalog.compareVersions(it, numbers(installed.version)) > 0 }
        // As Android compares them: a lower versionCode is refused
        is Companions.Source.Link -> offered(source)
            .takeIf { it.pkg == app.pkg && it.versionCode > installed.code }
            ?.versionName
    }

    /** The APK the link serves now. */
    private fun offered(link: Companions.Source.Link): ApkManifest.Info {
        val head = head(URL(link.url))
        try {
            val code = head.responseCode
            if (code != 200) throw IOException("HTTP $code for ${link.url}")
            val url = head.url
            if (url.protocol != "https" || url.host !in link.hosts) throw IOException("unexpected host ${url.host}")
            val etag = head.getHeaderField("ETag")
            seen[link.url]?.let { if (it.first == etag) return it.second }
            val info = ApkManifest.read(head.contentLengthLong) { offset, length -> range(url, etag, offset, length) }
            if (etag != null) seen[link.url] = etag to info
            return info
        } finally {
            head.disconnect()
        }
    }

    /** A HEAD request's answer. The redirects are followed here: Android's own turns a HEAD into a GET. */
    private fun head(from: URL): HttpURLConnection {
        var url = from
        repeat(MAX_REDIRECTS) {
            val conn = open(url)
            conn.requestMethod = "HEAD"
            conn.instanceFollowRedirects = false
            if (conn.responseCode !in 300..399) return conn
            val location = conn.getHeaderField("Location")
            conn.disconnect()
            url = URL(url, location ?: throw IOException("redirect without a location"))
        }
        throw IOException("too many redirects for $from")
    }

    private fun range(url: URL, etag: String?, offset: Long, length: Int): ByteArray {
        val conn = open(url)
        conn.setRequestProperty("Range", "bytes=$offset-${offset + length - 1}")
        // Another file published meanwhile is answered with all of it (200), not with a part of the new one
        if (etag != null) conn.setRequestProperty("If-Range", etag)
        try {
            val code = conn.responseCode
            if (code != 206) throw IOException("HTTP $code for a range of $url")
            return ByteArray(length).also { DataInputStream(conn.inputStream).readFully(it) }
        } finally {
            conn.disconnect()
        }
    }

    private fun open(url: URL): HttpURLConnection = (url.openConnection() as HttpURLConnection).apply {
        connectTimeout = 10_000
        readTimeout = 10_000
        // The bytes and the length of the file as it is (Android asks for gzip by itself)
        setRequestProperty("Accept-Encoding", "identity")
    }

    private fun awaitOtherDownloads(id: String) {
        // Waiting first, so two VPN apps do not wait for each other
        InstallJobs.setPhase(id, InstallJobs.WAITING)
        while (InstallJobs.snapshot().any { it.key != id && it.value == InstallJobs.DOWNLOADING }) Thread.sleep(500)
    }

    /**
     * What to do after the app is replaced, when it was connected. AdGuard turns its protection on again by itself,
     * AdGuard VPN only with some of its settings: the update is done once it is back, and it is asked to (its Automation)
     * when it does not do so by itself.
     */
    private fun reconnectAfter(ctx: Context, pkg: String): () -> Unit {
        if (pkg != Companions.ADGUARD && pkg != Companions.ADGUARD_VPN) return {}
        if (!connected(ctx, pkg)) return {}
        return {
            if (!awaitConnected(ctx, pkg, RECONNECT_WAIT_S)) {
                AppLog.i(TAG, "$pkg did not reconnect by itself: asked to")
                val asked = if (pkg == Companions.ADGUARD) {
                    Automation.adguard(ctx, TunnelSettings(ctx), "start")
                } else {
                    Automation.adguardVpn(ctx, TunnelSettings(ctx), "connect")
                }
                if (asked) awaitConnected(ctx, pkg, ASKED_WAIT_S)
            }
        }
    }

    private fun awaitConnected(ctx: Context, pkg: String, seconds: Int): Boolean = (1..seconds).any {
        Thread.sleep(1000)
        connected(ctx, pkg)
    }

    /** The app is connected: it is the device's VPN, or (AdGuard VPN in SOCKS5 mode) its proxy answers. */
    private fun connected(ctx: Context, pkg: String): Boolean {
        if (pkg == Companions.ADGUARD_VPN) {
            val o = TunnelSettings(ctx).options
            val socks = o.exitHost == "127.0.0.1" && runCatching {
                Socket().use { it.connect(InetSocketAddress(o.exitHost, o.exitPort), 500) }
            }.isSuccess
            if (socks) return true
        }
        return ShizukuShell.exec(listOf("dumpsys", "connectivity"), timeoutSeconds = 10)
            .output.contains("ni{VPN CONNECTED extra: VPN:$pkg")
    }

    private fun shown(app: Companions.Updatable, version: String): String =
        if (app.source is Companions.Source.Releases) numbers(version) else version

    private fun row(app: Companions.Updatable, installed: Installed, found: Result<String?>?): JSONObject = JSONObject()
        .put("id", app.id)
        .put("name", app.name)
        .put("pkg", app.pkg)
        .put("companion", true)
        .put("description", "")
        .put("releasesUrl", "")
        .put("installed", shown(app, installed.version))
        .put("latest", found?.getOrNull() ?: JSONObject.NULL)
        .put("latestError", found?.exceptionOrNull()?.let { it.message ?: it.javaClass.simpleName } ?: JSONObject.NULL)

    private fun failure(code: String, message: String) =
        JSONObject().put("ok", false).put("code", code).put("message", message)
}
