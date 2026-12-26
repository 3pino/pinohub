package dev.pinohub.hub.installer

import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.threepino.shizuku.ShizukuShell
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * Installs and updates the catalog's apps with the shell's rights (Shizuku), as `adb install`
 * would. Steps: the latest release's tag, the APK of that tag into pinohub's own storage (which no
 * other app can write), Android's own reading of the file (package, version, signer), then
 * `pm install`. All calls block.
 */
object Installer {
    private const val TAG = "Installer"
    private const val MAX_APK_BYTES = 400L * 1024 * 1024

    /** Why an install stopped. [code] goes to the screen, which words it. */
    class Failure(val code: String, message: String) : Exception(message)

    data class Latest(val tag: String, val version: String)

    /**
     * The release to install: the latest one, or with [beta] the newest of the latest and the
     * pre-releases. Null: no release yet.
     */
    fun latest(entry: Catalog.Entry, beta: Boolean): Latest? {
        val stable = stable(entry)
        val pre: List<String> = if (!beta) emptyList() else runCatching { tagsInAtom(entry) }
            .onFailure { AppLog.w(TAG, "releases.atom of ${entry.repo}: ${it.message}") }
            .getOrDefault(emptyList())
        // Newest first; the newest one that is really out (see [published]) is the answer
        val tags = (listOfNotNull(stable?.tag) + pre).distinct().sortedWith { a, b -> Catalog.compareVersions(b, a) }
        val tag = tags.take(3).firstOrNull { published(entry, it) } ?: return null
        return Latest(tag, Catalog.versionOf(tag))
    }

    /**
     * Whether the APK of [tag] can be downloaded. A draft's files cannot (404), and a tag can be seen while its
     * release is still being made (the builds run, and the release action publishes it at the end: 3pino/works
     * docs/release.md), so such a tag is not offered: installing it would end in a 404. The APK itself is looked
     * for (not `latest.json`, which an Android-only app such as Widfull does not have).
     */
    private fun published(entry: Catalog.Entry, tag: String): Boolean {
        val conn = URL(entry.downloadUrl(tag)).openConnection() as HttpURLConnection
        // The first answer is enough: a redirect to the file when it is there, 404 when it is not
        conn.instanceFollowRedirects = false
        conn.connectTimeout = 10_000
        conn.readTimeout = 10_000
        conn.requestMethod = "HEAD"
        try {
            val code = conn.responseCode
            if (code == 404) return false
            if (code !in 200..399) throw IOException("HTTP $code from ${entry.repo}")
            return true
        } finally {
            conn.disconnect()
        }
    }

    /** The tags in `releases.atom` (pre-releases included). */
    private fun tagsInAtom(entry: Catalog.Entry): List<String> {
        val conn = URL("https://github.com/${entry.repo}/releases.atom").openConnection() as HttpURLConnection
        conn.connectTimeout = 10_000
        conn.readTimeout = 10_000
        try {
            val code = conn.responseCode
            if (code == 404) return emptyList()
            if (code != 200) throw IOException("HTTP $code from ${entry.repo}")
            val text = conn.inputStream.use { it.readBytes().toString(Charsets.UTF_8) }
            return Catalog.tagsFromAtom(entry.repo, text)
        } finally {
            conn.disconnect()
        }
    }

    /** The latest release, read from GitHub's redirect (no API, so no rate limit). Null: no release yet. */
    private fun stable(entry: Catalog.Entry): Latest? {
        val conn = URL("https://github.com/${entry.repo}/releases/latest").openConnection() as HttpURLConnection
        conn.instanceFollowRedirects = false
        conn.connectTimeout = 10_000
        conn.readTimeout = 10_000
        conn.requestMethod = "HEAD"
        try {
            val code = conn.responseCode
            if (code == 404) return null
            if (code !in 300..399) throw IOException("HTTP $code from ${entry.repo}")
            val tag = Catalog.tagFromLatestRedirect(entry.repo, conn.getHeaderField("Location")) ?: return null
            return Latest(tag, Catalog.versionOf(tag))
        } finally {
            conn.disconnect()
        }
    }

    /** What an install reports while it runs (the apps that asked for their own update show it). */
    interface Progress {
        /** [total] is -1 when the server does not say. */
        fun downloading(downloaded: Long, total: Long) {}
        /** Another install holds Shizuku; this one waits for its turn. */
        fun waiting() {}
        fun installing() {}
    }

    /** The apps screen's install. */
    fun install(
        ctx: Context,
        entry: Catalog.Entry,
        beta: Boolean,
        progress: Progress = object : Progress {},
    ): Latest {
        requireShizuku(ctx)
        val latest = latest(entry, beta) ?: throw Failure("no_release", "no release in ${entry.repo}")
        val apk = fetch(ctx, entry, latest, progress, subdir = entry.id)
        try {
            installFetched(ctx, entry, latest, apk, progress)
        } finally {
            apk.delete()
        }
        return latest
    }

    /** Throws [Failure] `shizuku_<state>` while Shizuku is not ready. */
    fun requireShizuku(ctx: Context) {
        val state = ShizukuShell.state(ctx)
        if (state != ShizukuShell.State.READY) throw Failure("shizuku_${state.code}", "Shizuku is $state")
    }

    /**
     * Downloads the APK of the release [latest] into the folder [subdir] and checks it. The caller installs it
     * ([installFetched]) and deletes it. Downloads run concurrently with other apps'.
     */
    fun fetch(ctx: Context, entry: Catalog.Entry, latest: Latest, progress: Progress, subdir: String): File {
        requireShizuku(ctx)
        return InstallJobs.withDir("apks/$subdir") {
            // Not the cache: Android may clear that while the APK is held
            val dir = File(ctx.noBackupFilesDir, "apks/$subdir").apply { mkdirs() }
            dir.listFiles()?.forEach { it.delete() }
            val apk = File(dir, entry.assetName(latest.version))
            AppLog.i(TAG, "downloading ${entry.id} ${latest.tag}")
            try {
                // Only GitHub's release downloads (the redirect goes to its asset host).
                download(entry.downloadUrl(latest.tag), apk, progress) { it == "github.com" || it.endsWith(".githubusercontent.com") }
                verify(ctx, entry.pkg, entry.certSha256, apk, latest.version)
            } catch (t: Throwable) {
                apk.delete()
                throw t
            }
            apk
        }
    }

    /**
     * Installs the [apk] that [fetch] got, checking its package, version and signer again right before. Only one
     * `pm install` runs at a time ([InstallJobs]). [beforeInstall] runs when it is this file's turn and before
     * [Progress.installing] is told; what it throws stops the install.
     */
    fun installFetched(
        ctx: Context,
        entry: Catalog.Entry,
        latest: Latest,
        apk: File,
        progress: Progress,
        beforeInstall: () -> Unit = {},
    ) {
        InstallJobs.withDir("apks/${apk.parentFile?.name}") {
            InstallJobs.withInstallLock(onWait = { progress.waiting() }) {
                requireShizuku(ctx)
                verify(ctx, entry.pkg, entry.certSha256, apk, latest.version)
                beforeInstall()
                AppLog.i(TAG, "installing ${entry.id} ${latest.version}")
                progress.installing()
                pmInstall(ctx, apk)
                AppLog.i(TAG, "installed ${entry.id} ${latest.version}")
            }
        }
    }

    /**
     * Removes the APKs an earlier run left: Android ends pinohub while it installs itself, before it can delete its own
     * APK. Versions before this one kept them in external storage ([roots]), where Auto Backup took them.
     */
    fun clearLeftovers(vararg roots: File?) {
        roots.filterNotNull().forEach { File(it, "apks").deleteRecursively() }
    }

    /**
     * Installs AdGuard or AdGuard VPN from its official APK (no version to compare: whatever the
     * link serves, if the package and the signer are right). Returns the installed version.
     */
    fun installCompanion(ctx: Context, app: Companions.App): String {
        requireShizuku(ctx)
        val subdir = "apks/companion-${app.id}"
        return InstallJobs.withDir(subdir) {
            val dir = File(ctx.noBackupFilesDir, subdir).apply { mkdirs() }
            dir.listFiles()?.forEach { it.delete() }
            val apk = File(dir, "${app.id}.apk")
            AppLog.i(TAG, "downloading ${app.id} from ${app.apkUrl}")
            download(app.apkUrl, apk, object : Progress {}) { it in app.apkHosts }
            try {
                verify(ctx, app.pkg, app.certSha256, apk, null)
                InstallJobs.withInstallLock {
                    requireShizuku(ctx)
                    // Once more, now that it is this file's turn (it waited while another app installed)
                    val version = verify(ctx, app.pkg, app.certSha256, apk, null)
                    AppLog.i(TAG, "installing ${app.id} $version")
                    pmInstall(ctx, apk)
                    AppLog.i(TAG, "installed ${app.id} $version")
                    version
                }
            } finally {
                apk.delete()
            }
        }
    }

    private fun download(url: String, dest: File, progress: Progress, allowedHost: (String) -> Boolean) {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 60_000
        try {
            val code = conn.responseCode
            if (code != 200) throw Failure("download_failed", "HTTP $code for $url")
            val length = conn.contentLengthLong
            if (length > MAX_APK_BYTES) throw Failure("download_failed", "too large: $length bytes")
            val host = conn.url.host
            if (!allowedHost(host)) {
                throw Failure("download_failed", "unexpected host $host")
            }
            var total = 0L
            var told = 0L
            progress.downloading(0, length)
            conn.inputStream.use { input ->
                dest.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        total += n
                        if (total > MAX_APK_BYTES) throw Failure("download_failed", "too large")
                        out.write(buf, 0, n)
                        if (total - told >= 256 * 1024) {
                            told = total
                            progress.downloading(total, length)
                        }
                    }
                }
            }
            progress.downloading(total, length)
        } catch (f: Failure) {
            throw f
        } catch (e: IOException) {
            throw Failure("download_failed", e.message ?: e.javaClass.simpleName)
        } finally {
            conn.disconnect()
        }
    }

    /** Checks package, version (when given) and signer; returns the APK's version. */
    private fun verify(ctx: Context, pkg: String, certSha256: String, apk: File, version: String?): String {
        val info = ApkCheck.read(ctx, apk) ?: throw Failure("bad_package", "not an APK")
        if (info.pkg != pkg) throw Failure("bad_package", "package ${info.pkg}, expected $pkg")
        if (version != null && Catalog.compareVersions(info.versionName, version) != 0) {
            throw Failure("bad_package", "version ${info.versionName}, expected $version")
        }
        val pinned = Catalog.normalizeCert(certSha256)
        if (pinned !in info.certs) throw Failure("bad_signature", "signer ${info.certs} is not the pinned one")
        // Android refuses an update with another signer anyway; say why before trying.
        if (Companions.installed(ctx, pkg) && pinned !in ApkCheck.installedCerts(ctx, pkg)) {
            throw Failure("installed_other_signer", "the installed $pkg has another signer")
        }
        return info.versionName
    }

    /**
     * `pm install` as the shell user. The shell cannot read pinohub's own storage, so the file is streamed on stdin:
     * all of it is in Android's session before the install commits, so pinohub replacing itself does not cut it.
     */
    private fun pmInstall(ctx: Context, apk: File) {
        val command = listOf("pm", "install", "-r", "-i", ctx.packageName, "--user", "current", "-S", apk.length().toString())
        val r = ShizukuShell.exec(command) { out ->
            apk.inputStream().use { it.copyTo(out, 64 * 1024) }
        }
        if (!r.output.contains("Success")) {
            throw Failure("install_failed", r.output.lines().lastOrNull { it.isNotBlank() } ?: "exit ${r.exitCode}")
        }
    }
}
