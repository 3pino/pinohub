package dev.pinohub.hub.installer

import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.pinohub.hub.Hub
import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * The apps screen's installs (development/installer.md), in the core's process. A running app saves and interrupts
 * right before its `pm install`; one that does not save from the background is brought to the front and asked again
 * ([FrontSave]). One install can take several calls: it stops to ask about work that started since the screen's
 * question, about updating an app that cannot save and, for pinohub itself, for the screen to save; the checked APK is
 * held for the next call (`resume`) until [discard].
 */
object ScreenInstall {
    private const val TAG = "ScreenInstall"

    private class Held(val latest: Installer.Latest, val apk: File)

    /** What stopped an install before `pm install`. */
    private class Stopped(val gate: Survey.Gate) : Exception()

    private val held = ConcurrentHashMap<String, Held>()

    /** The work that updating [ids] would interrupt. */
    fun work(ctx: Context, ids: List<String>): List<AppWork> =
        Survey.survey(ids, Catalog.ENTRIES, tailnet = TunnelService.state == CoreState.Running) {
            RunningApps.status(ctx, it.pkg)
        }

    fun json(work: List<AppWork>): JSONArray = JSONArray().also { out ->
        work.forEach {
            out.put(JSONObject().put("id", it.id).put("name", it.name).put("work", JSONArray(it.work)).put("mark", it.mark))
        }
    }

    /**
     * Installs or updates a catalog app. `{ ok: true, version }`, `{ ok: false, code: "confirm", apps }`,
     * `{ ok: false, code: "unsaved", name }` (it did not save: with `discard`, it is updated all the same),
     * `{ ok: false, code: "save" }` (pinohub's own: the screen saves, and calls again) or `{ ok: false, code, message }`.
     * Updating pinohub itself ends both processes when Android replaces it. A companion app's update
     * ([CompanionUpdates]) asks nothing.
     */
    fun install(ctx: Context, a: JSONObject): JSONObject {
        val id = a.getString("id")
        Companions.updatable(id)?.let { return CompanionUpdates.install(ctx, it) }
        val entry = Catalog.byId(id) ?: throw IllegalArgumentException("unknown app")
        if (!InstallJobs.begin(entry.id)) return failure("busy", "このアプリのインストールを実行中です")
        var ready: Held? = null
        var keep = false
        try {
            Installer.requireShizuku(ctx)
            val progress = progress(entry.id)
            val before = held.remove(entry.id)
            val got = before?.takeIf { a.optBoolean("resume") && it.apk.isFile } ?: run {
                before?.apk?.delete()
                val latest = Installer.latest(entry, TunnelSettings(ctx).beta)
                    ?: throw Installer.Failure("no_release", "no release in ${entry.repo}")
                Held(latest, Installer.fetch(ctx, entry, latest, progress, subdir = entry.id))
            }
            ready = got
            val confirmed = marks(a.optJSONObject("confirmed"))
            val answer = if (entry.id == UpdateRules.SELF) {
                installSelf(ctx, entry, got, confirmed, a, progress)
            } else {
                replace(ctx, entry, got, confirmed, progress, discard = a.optBoolean("discard"))
            }
            keep = answer.optString("code") in KEPT
            return answer
        } catch (f: Installer.Failure) {
            AppLog.w(TAG, "install ${entry.id} failed: ${f.code}: ${f.message}")
            return failure(f.code, f.message ?: f.code)
        } finally {
            val done = ready
            if (done != null) {
                if (keep) held[entry.id] = done else done.apk.delete()
            }
            InstallJobs.end(entry.id)
        }
    }

    /** The user cancelled: the APK held for the next call is let go. */
    fun discard(id: String) {
        held.remove(id)?.apk?.delete()
    }

    /**
     * Before pinohub's update from the settings screen (the system's installer), whose screen has saved: the service's
     * work that was [confirmed] is interrupted.
     */
    fun prepareOwn(ctx: Context, confirmed: String?) {
        waitForOtherInstalls()
        val entry = Catalog.byId(UpdateRules.SELF) ?: return
        val gate = Survey.gate(entry, RunningApps.prepare(ctx, ctx.packageName, confirmed))
        // New work since the question: the button says it failed, and asks when pressed again
        if (gate != Survey.Gate.Go) throw IllegalStateException("保存できませんでした")
        SelfUpdate.askReopen(ctx.filesDir, Hub.versionName())
    }

    /**
     * Has the app save and interrupt, and installs; with [discard], also when it could not save. [beforeInstall] runs
     * once it may be installed, right before `pm install`.
     */
    private fun replace(
        ctx: Context,
        entry: Catalog.Entry,
        ready: Held,
        confirmed: Map<String, String>,
        progress: Installer.Progress,
        discard: Boolean = false,
        beforeInstall: () -> Unit = {},
    ): JSONObject {
        /** Set once the app was brought to the front: whether pinohub's screen was on screen until then. */
        var cameFromScreen: Boolean? = null
        var installed = false
        try {
            Installer.installFetched(ctx, entry, ready.latest, ready.apk, progress) {
                val gate = FrontSave.save(
                    FrontSave.App(
                        prepare = { prepare(ctx, entry, confirmed[entry.id]) },
                        visible = { RunningApps.windowVisible(ctx, entry.pkg) },
                        open = {
                            AppLog.i(TAG, "${entry.id}: brought to the front to save")
                            cameFromScreen = RunningApps.screenVisible(ctx)
                            RunningApps.open(ctx, entry.pkg)
                        },
                    ),
                )
                if (discard && FrontSave.notSaved(gate)) {
                    AppLog.w(TAG, "${entry.id}: updated without saving, as the user said")
                } else if (gate != Survey.Gate.Go) {
                    throw Stopped(gate)
                }
                beforeInstall()
            }
            installed = true
        } catch (s: Stopped) {
            return when (val gate = s.gate) {
                is Survey.Gate.Ask -> confirm(listOf(gate.work))
                is Survey.Gate.Stop -> {
                    AppLog.w(TAG, "${entry.id} is not installed: ${gate.code} (${gate.detail})")
                    // The screen asks whether to update without saving
                    val code = if (FrontSave.notSaved(gate)) UNSAVED else gate.code
                    failure(code, gate.message).put("name", entry.name)
                }
                Survey.Gate.Go -> throw s
            }
        } finally {
            // Back to pinohub's screen. After an install, only if the user was there: else what was on screen returns
            if (cameFromScreen == true || (cameFromScreen == false && !installed)) RunningApps.open(ctx, ctx.packageName)
        }
        return JSONObject().put("ok", true).put("version", ready.latest.version)
    }

    private fun prepare(ctx: Context, entry: Catalog.Entry, confirmed: String?): Survey.Gate {
        val gate = Survey.gate(entry, RunningApps.prepare(ctx, entry.pkg, confirmed))
        if (gate is Survey.Gate.Stop) AppLog.w(TAG, "${entry.id} did not prepare: ${gate.code} (${gate.detail})")
        return gate
    }

    private fun installSelf(
        ctx: Context,
        entry: Catalog.Entry,
        ready: Held,
        confirmed: Map<String, String>,
        a: JSONObject,
        progress: Installer.Progress,
    ): JSONObject {
        // The screen saves what it shows before the new version replaces it
        if (!a.optBoolean("saved")) return failure("save", "")
        InstallJobs.setPhase(entry.id, InstallJobs.WAITING)
        waitForOtherInstalls()
        // Also the other apps' work over the tailnet that began during the download
        val started = Survey.unconfirmed(work(ctx, listOf(entry.id)), confirmed)
        if (started.isNotEmpty()) return confirm(started)
        try {
            return replace(ctx, entry, ready, confirmed, progress) {
                // The last things before Android ends pinohub
                SelfUpdate.keepResults(ctx.filesDir, a.optJSONArray("results") ?: JSONArray(), ready.latest.version)
                if (RunningApps.screenVisible(ctx)) SelfUpdate.askReopen(ctx.filesDir, Hub.versionName())
            }
        } catch (t: Throwable) {
            SelfUpdate.forget(ctx.filesDir)
            throw t
        }
    }

    /** Pinohub's update ends every install it runs: those go first. */
    private fun waitForOtherInstalls() {
        while (InstallJobs.snapshot().keys.any { it != UpdateRules.SELF } || AppUpdates.running()) Thread.sleep(200)
    }

    private fun progress(id: String) = object : Installer.Progress {
        override fun downloading(downloaded: Long, total: Long) {
            InstallJobs.setPhase(id, InstallJobs.DOWNLOADING)
        }

        override fun waiting() {
            InstallJobs.setPhase(id, InstallJobs.WAITING)
        }

        override fun installing() {
            InstallJobs.setPhase(id, InstallJobs.INSTALLING)
        }
    }

    private fun marks(confirmed: JSONObject?): Map<String, String> =
        confirmed?.keys()?.asSequence()?.associateWith { confirmed.getString(it) }.orEmpty()

    private fun confirm(work: List<AppWork>) = failure("confirm", "").put("apps", json(work))

    private fun failure(code: String, message: String) =
        JSONObject().put("ok", false).put("code", code).put("message", message)

    private const val UNSAVED = "unsaved"

    /** The answers after which the screen calls again. */
    private val KEPT = setOf("confirm", "save", UNSAVED)
}
