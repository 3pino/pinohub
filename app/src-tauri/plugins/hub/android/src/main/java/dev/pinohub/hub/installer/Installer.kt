package dev.pinohub.hub.installer

import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import java.io.File
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * Installs and updates the catalog's apps with the shell's rights (Shizuku), as `adb install`
 * would. Steps: the latest release's tag, the APK of that tag, Android's own reading of the
 * file (package, version, signer), then `pm install`. All calls block.
 */
object Installer {
    private const val TAG = "Installer"
    private const val MAX_APK_BYTES = 400L * 1024 * 1024

    /** Why an install stopped. [code] goes to the screen, which words it. */
    class Failure(val code: String, message: String) : Exception(message)

    data class Latest(val tag: String, val version: String)

    /** The latest release, read from GitHub's redirect (no API, so no rate limit). Null: no release yet. */
    fun latest(entry: Catalog.Entry): Latest? {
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

    /** One install at a time (they share the download dir). */
    @Synchronized
    fun install(ctx: Context, entry: Catalog.Entry): Latest {
        val state = ShizukuShell.state(ctx)
        if (state != ShizukuShell.State.READY) throw Failure("shizuku_${state.code}", "Shizuku is $state")

        val latest = latest(entry) ?: throw Failure("no_release", "no release in ${entry.repo}")
        val dir = File(ctx.getExternalFilesDir(null), "apks").apply { mkdirs() }
        dir.listFiles()?.forEach { it.delete() }
        val apk = File(dir, entry.assetName(latest.version))
        AppLog.i(TAG, "downloading ${entry.id} ${latest.tag}")
        download(entry.downloadUrl(latest.tag), apk)

        try {
            verify(ctx, entry, apk, latest.version)
            AppLog.i(TAG, "installing ${entry.id} ${latest.version}")
            pmInstall(ctx, apk)
            AppLog.i(TAG, "installed ${entry.id} ${latest.version}")
            return latest
        } finally {
            apk.delete()
        }
    }

    private fun download(url: String, dest: File) {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 15_000
        conn.readTimeout = 60_000
        try {
            val code = conn.responseCode
            if (code != 200) throw Failure("download_failed", "HTTP $code for $url")
            val length = conn.contentLengthLong
            if (length > MAX_APK_BYTES) throw Failure("download_failed", "too large: $length bytes")
            // Only GitHub's release downloads (the redirect goes to its asset host).
            val host = conn.url.host
            if (host != "github.com" && !host.endsWith(".githubusercontent.com")) {
                throw Failure("download_failed", "unexpected host $host")
            }
            var total = 0L
            conn.inputStream.use { input ->
                dest.outputStream().use { out ->
                    val buf = ByteArray(64 * 1024)
                    while (true) {
                        val n = input.read(buf)
                        if (n < 0) break
                        total += n
                        if (total > MAX_APK_BYTES) throw Failure("download_failed", "too large")
                        out.write(buf, 0, n)
                    }
                }
            }
        } catch (f: Failure) {
            throw f
        } catch (e: IOException) {
            throw Failure("download_failed", e.message ?: e.javaClass.simpleName)
        } finally {
            conn.disconnect()
        }
    }

    private fun verify(ctx: Context, entry: Catalog.Entry, apk: File, version: String) {
        val info = ApkCheck.read(ctx, apk) ?: throw Failure("bad_package", "not an APK")
        if (info.pkg != entry.pkg) throw Failure("bad_package", "package ${info.pkg}, expected ${entry.pkg}")
        if (Catalog.compareVersions(info.versionName, version) != 0) {
            throw Failure("bad_package", "version ${info.versionName}, expected $version")
        }
        val pinned = Catalog.normalizeCert(entry.certSha256)
        if (pinned !in info.certs) throw Failure("bad_signature", "signer ${info.certs} is not the pinned one")
        // Android refuses an update with another signer anyway; say why before trying.
        if (Companions.installed(ctx, entry.pkg) && pinned !in ApkCheck.installedCerts(ctx, entry.pkg)) {
            throw Failure("installed_other_signer", "the installed ${entry.pkg} has another signer")
        }
    }

    /**
     * `pm install` as the shell user. The file path first (it survives pinohub replacing itself,
     * since nothing streams from this process); if the shell cannot read it, stream it on stdin.
     */
    private fun pmInstall(ctx: Context, apk: File) {
        val base = listOf("pm", "install", "-r", "-i", ctx.packageName, "--user", "current")
        var r = ShizukuShell.exec(base + apk.path)
        if (!r.ok && !r.output.contains("Success")) {
            AppLog.w(TAG, "pm install by path failed (${r.exitCode}): ${r.output.take(300)}; streaming instead")
            r = ShizukuShell.exec(base + listOf("-S", apk.length().toString())) { out ->
                apk.inputStream().use { it.copyTo(out, 64 * 1024) }
            }
        }
        if (!r.output.contains("Success")) {
            throw Failure("install_failed", r.output.lines().lastOrNull { it.isNotBlank() } ?: "exit ${r.exitCode}")
        }
    }
}
