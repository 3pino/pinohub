package dev.pinohub.hub.installer

import android.content.Context
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.link.Link
import dev.threepino.shizuku.ShizukuShell
import java.io.File
import kotlin.concurrent.thread

/**
 * The 3pino Works apps ask pinohub to update themselves (development/link.md, "更新を頼む"): tauri-kit's
 * `apk-updater` calls `update_download` and `update_install` with the tag it found (the app saves between them), or
 * `update` for both at once, and reads `update_status` until the app is replaced. Pinohub installs only the asking app
 * ([Link.trusted] checked its signer), only from the catalog's repository, only a newer version, and only an APK signed
 * with the catalog's certificate ([Installer.installFetched]), so an app cannot make pinohub install anything else.
 * The app is opened again after the install: its button was pressed.
 */
object AppUpdates {
    private const val TAG = "AppUpdates"

    private val jobs = UpdateJobs()

    /** Null when pinohub can install now (Shizuku is ready), else why not (`shizuku_<state>`). */
    fun notReady(ctx: Context): String? {
        val state = ShizukuShell.state(ctx)
        return if (state == ShizukuShell.State.READY) null else "shizuku_${state.code}"
    }

    /** `update_ready`: whether the app may hand its update to pinohub. */
    fun ready(ctx: Context): Bundle {
        val why = notReady(ctx)
        return answer(why == null, why ?: "")
    }

    /** `update`: starts installing [tag] of the asking app. Answers at once; the install goes on in the background. */
    fun start(ctx: Context, entry: Catalog.Entry, tag: String?): Bundle = fetch(ctx, entry, tag, install = true)

    /** `update_download`: as `update`, but the APK is held for `update_install` once it is downloaded and checked. */
    fun download(ctx: Context, entry: Catalog.Entry, tag: String?): Bundle = fetch(ctx, entry, tag, install = false)

    @Synchronized
    private fun fetch(ctx: Context, entry: Catalog.Entry, tag: String?, install: Boolean): Bundle {
        sweep(ctx)
        refusal(ctx, entry, tag)?.let { return answer(false, it) }
        notReady(ctx)?.let { return answer(false, it) }
        tag!!
        val step = jobs.download(entry.pkg, tag, install)
        if (step is UpdateJobs.Step.Refused) return answer(false, step.reason)
        if (step !is UpdateJobs.Step.Start) return answer(true, "")
        val app = ctx.applicationContext
        val held = step.apk
        AppLog.i(TAG, "${entry.id} asked for $tag")
        work(entry, tag) {
            if (held != null) {
                replace(app, entry, tag, held)
            } else {
                val apk = Installer.fetch(app, entry, latest(tag), progress(entry), subdir = "app-${entry.id}")
                if (jobs.fetched(entry.pkg, apk)) {
                    replace(app, entry, tag, apk)
                } else {
                    // Held: let go after a day also when no app asks again
                    Handler(Looper.getMainLooper()).postDelayed({ sweep(app) }, UpdateJobs.HELD_MS + 1_000)
                }
            }
        }
        return answer(true, "")
    }

    /** `update_install`: installs what `update_download` holds. */
    @Synchronized
    fun install(ctx: Context, entry: Catalog.Entry, tag: String?): Bundle {
        if (tag == null) return answer(false, "bad_tag")
        sweep(ctx)
        // What is held stays for when Shizuku is ready again
        if (jobs.get(entry.pkg)?.state == UpdateJobs.DOWNLOADED) notReady(ctx)?.let { return answer(false, it) }
        val step = jobs.install(entry.pkg, tag)
        if (step is UpdateJobs.Step.Refused) return answer(false, step.reason)
        val apk = (step as? UpdateJobs.Step.Start)?.apk ?: return answer(true, "")
        val app = ctx.applicationContext
        work(entry, tag) { replace(app, entry, tag, apk) }
        return answer(true, "")
    }

    /** `update_status`: the asking app's install. `state` is empty when there is none. */
    fun status(ctx: Context, entry: Catalog.Entry): Bundle {
        sweep(ctx)
        val job = jobs.get(entry.pkg) ?: return answer(true, "").apply { putString("state", "") }
        return answer(true, "").apply {
            putString("tag", job.tag)
            putString("state", job.state)
            putLong("downloaded", job.downloaded)
            putLong("total", job.total)
            putString("error", job.error)
        }
    }

    /** Whether an app's update is being downloaded or installed (pinohub's own update waits for it). */
    fun running(): Boolean = jobs.running()

    /** Lets go what is held for an app that is gone or already has that version. */
    private fun sweep(ctx: Context) = jobs.sweep { pkg, tag ->
        val installed = runCatching { installedVersion(ctx, pkg) }.getOrNull()
        installed != null && Catalog.compareVersions(Catalog.versionOf(tag), installed) > 0
    }

    private fun work(entry: Catalog.Entry, tag: String, block: () -> Unit) {
        thread(name = "pinohub-app-update") {
            try {
                block()
            } catch (f: Installer.Failure) {
                AppLog.w(TAG, "${entry.id} $tag: ${f.code}: ${f.message}")
                jobs.failed(entry.pkg, f.code)
            } catch (t: Throwable) {
                AppLog.w(TAG, "${entry.id} $tag: ${t.message}")
                jobs.failed(entry.pkg, "install_failed")
            }
        }
    }

    /** Installs [apk] and opens the app again. The app saved before it asked: it is not told to here. */
    private fun replace(ctx: Context, entry: Catalog.Entry, tag: String, apk: File) {
        var reopen = false
        try {
            Installer.installFetched(ctx, entry, latest(tag), apk, progress(entry)) {
                // Not one the user closed meanwhile (a version without the mechanism cannot say that itself)
                reopen = RunningApps.running(entry.pkg) && Survey.reopen(RunningApps.status(ctx, entry.pkg))
            }
        } finally {
            apk.delete()
        }
        if (reopen) RunningApps.open(ctx, entry.pkg)
        jobs.done(entry.pkg)
    }

    private fun progress(entry: Catalog.Entry) = object : Installer.Progress {
        override fun downloading(downloaded: Long, total: Long) {
            jobs.progress(entry.pkg, downloaded, total)
        }

        override fun installing() {
            jobs.installing(entry.pkg)
        }
    }

    private fun latest(tag: String) = Installer.Latest(tag, Catalog.versionOf(tag))

    private fun refusal(ctx: Context, entry: Catalog.Entry, tag: String?): String? {
        val installed = runCatching { installedVersion(ctx, entry.pkg) }.getOrNull()
        return UpdateRules.refusal(entry, tag, installed)
    }

    private fun answer(ok: Boolean, reason: String) = Bundle().apply {
        putInt("v", Link.VERSION)
        putBoolean("ok", ok)
        putString("reason", reason)
    }

    private fun installedVersion(ctx: Context, pkg: String): String? =
        ctx.packageManager.getPackageInfo(pkg, 0).versionName
}
