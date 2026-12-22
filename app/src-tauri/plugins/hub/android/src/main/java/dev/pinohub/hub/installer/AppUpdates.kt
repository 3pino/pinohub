package dev.pinohub.hub.installer

import android.content.Context
import android.os.Bundle
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.link.Link
import dev.threepino.shizuku.ShizukuShell
import java.util.concurrent.ConcurrentHashMap
import kotlin.concurrent.thread

/**
 * The 3pino Works apps ask pinohub to update themselves (development/link.md, "更新を頼む"): tauri-kit's
 * `apk-updater` calls `update` with the tag it found, then reads `update_status` until the app is
 * replaced. Pinohub installs only the asking app ([Link.trusted] checked its signer), only from the
 * catalog's repository, only a newer version, and only an APK signed with the catalog's certificate
 * ([Installer.installRelease]), so an app cannot make pinohub install anything else.
 */
object AppUpdates {
    private const val TAG = "AppUpdates"

    data class Job(
        val tag: String,
        /** `downloading`, `installing`, `done` or `failed`. */
        val state: String,
        val downloaded: Long = 0,
        val total: Long = -1,
        /** The [Installer.Failure] code when [state] is `failed`. */
        val error: String = "",
    ) {
        val running get() = state == "downloading" || state == "installing"
    }

    private val jobs = ConcurrentHashMap<String, Job>()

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

    /**
     * `update`: starts installing [tag] of the asking app. Answers at once; the install goes on in the background.
     * Synchronized: the check for a running job and the new job are one step, so two calls at once for the same
     * app cannot both start (installs of different apps no longer wait for each other in [Installer]).
     */
    @Synchronized
    fun start(ctx: Context, entry: Catalog.Entry, tag: String?): Bundle {
        val installed = runCatching { installedVersion(ctx, entry.pkg) }.getOrNull()
        UpdateRules.refusal(entry, tag, installed)?.let { return answer(false, it) }
        notReady(ctx)?.let { return answer(false, it) }
        tag!!
        val current = jobs[entry.pkg]
        if (current != null && current.running) {
            // A second press while it runs: the same install goes on
            return if (current.tag == tag) answer(true, "") else answer(false, "busy")
        }
        jobs[entry.pkg] = Job(tag, "downloading")
        val app = ctx.applicationContext
        AppLog.i(TAG, "${entry.id} asked for $tag")
        thread(name = "pinohub-app-update") {
            try {
                Installer.installRelease(app, entry, Installer.Latest(tag, Catalog.versionOf(tag)), object : Installer.Progress {
                    override fun downloading(downloaded: Long, total: Long) {
                        jobs[entry.pkg] = Job(tag, "downloading", downloaded, total)
                    }

                    override fun installing() {
                        jobs[entry.pkg] = Job(tag, "installing")
                    }
                })
                jobs[entry.pkg] = Job(tag, "done")
            } catch (f: Installer.Failure) {
                AppLog.w(TAG, "${entry.id} $tag: ${f.code}: ${f.message}")
                jobs[entry.pkg] = Job(tag, "failed", error = f.code)
            } catch (t: Throwable) {
                AppLog.w(TAG, "${entry.id} $tag: ${t.message}")
                jobs[entry.pkg] = Job(tag, "failed", error = "install_failed")
            }
        }
        return answer(true, "")
    }

    /** `update_status`: the asking app's install. `state` is empty when there is none. */
    fun status(entry: Catalog.Entry): Bundle {
        val job = jobs[entry.pkg] ?: return answer(true, "").apply { putString("state", "") }
        return answer(true, "").apply {
            putString("tag", job.tag)
            putString("state", job.state)
            putLong("downloaded", job.downloaded)
            putLong("total", job.total)
            putString("error", job.error)
        }
    }

    private fun answer(ok: Boolean, reason: String) = Bundle().apply {
        putInt("v", Link.VERSION)
        putBoolean("ok", ok)
        putString("reason", reason)
    }

    private fun installedVersion(ctx: Context, pkg: String): String? =
        ctx.packageManager.getPackageInfo(pkg, 0).versionName
}
