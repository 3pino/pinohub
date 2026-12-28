package dev.pinohub.hub.sync

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.os.Build
import android.os.IBinder
import android.os.RemoteException
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.DeviceName
import dev.pinohub.hub.core.Core
import dev.pinohub.hub.data.DataFolder
import dev.pinohub.hub.diag.DiagReport
import dev.pinohub.hub.tunnel.TunnelSettings
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors

/**
 * Pinohub Sync as the core's process sees it (development/sync.md, 「Android の Pinohub」). The engine has a process of
 * its own, `:sync` ([SyncEngine]). The core keeps that process while there is a sync folder, tells it what happens,
 * passes it the screen's commands, and answers what it asks ([env], [keep]).
 */
object SyncCore {
    private const val TAG = "Sync"

    private const val UNAVAILABLE = "同期を開始できません"

    /** Android 11: 「すべてのファイルへのアクセス」, without which other apps' files cannot be seen. */
    const val MIN_SDK = 30

    /** A failure meant for the screen: its message is shown, nothing is logged. */
    class Refused(message: String) : Exception(message)

    private val telling = Executors.newSingleThreadExecutor { r -> Thread(r, "pinohub-sync-core").apply { isDaemon = true } }

    /** Whether the sync's process is bound. */
    private var bound = false

    private var connection: ServiceConnection? = null

    /** At the start of the core's process (and so after a reboot and an update): the folders synchronise again. */
    fun resume(ctx: Context) = wake(ctx)

    /** Something happened after which the folders (or one, by its id) may differ. */
    fun wake(ctx: Context, folder: String? = null) {
        val app = ctx.applicationContext
        if (Build.VERSION.SDK_INT < MIN_SDK) return
        telling.execute {
            if (!hasFolders(app)) return@execute SyncJob.schedule(app, false)
            keep(app, true)
            runCatching { tell(app, "wake", JSONObject().put("folder", folder ?: JSONObject.NULL)) }
                .onFailure { AppLog.w(TAG, "the sync could not be told (${it.javaClass.simpleName})", change = true) }
        }
    }

    /**
     * Keeps the sync's process, or lets it go. While the core is bound to it, it ranks as the core does: with the
     * service running, the system neither freezes it nor ends it for memory.
     */
    @Synchronized
    fun keep(ctx: Context, wanted: Boolean) {
        if (wanted == bound) return
        val app = ctx.applicationContext
        if (!wanted) {
            connection?.let { runCatching { app.unbindService(it) } }
            connection = null
            bound = false
            return
        }
        val held = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName?, service: IBinder?) {}

            // The system starts it again, and it starts its folders
            override fun onServiceDisconnected(name: ComponentName?) {}

            override fun onBindingDied(name: ComponentName?) {
                keep(app, false)
                wake(app)
            }
        }
        bound = runCatching { app.bindService(Intent(app, SyncService::class.java), held, Context.BIND_AUTO_CREATE) }
            .getOrDefault(false)
        connection = held
        if (!bound) AppLog.w(TAG, "the sync's process could not be bound", change = true)
    }

    /** The screen's commands, and the settings which are Android's own. Throws [Refused] with what the screen says. */
    fun call(ctx: Context, method: String, args: JSONObject): Any {
        val app = ctx.applicationContext
        if (Build.VERSION.SDK_INT < MIN_SDK) throw Refused("このバージョンの Android は未対応です")
        when (method) {
            "sync_mobile" -> return TunnelSettings(app).syncMobile
            "sync_set_mobile" -> {
                TunnelSettings(app).syncMobile = args.getBoolean("on")
                wake(app)
                return JSONObject.NULL
            }
            // Without a folder nothing runs, and this is all there is to say
            "sync_status" -> if (!hasFolders(app)) {
                return JSONObject().put("folders", JSONArray()).put("attention", 0).put("unreadable", false)
            }
        }
        keeping(method, hasFolders(app))?.let { keep(app, it) }
        return try {
            tell(app, "call", JSONObject().put("method", method).put("args", args)).opt("value") ?: JSONObject.NULL
        } catch (e: IllegalStateException) {
            // the sync's answer: what the screen is to say
            throw Refused(e.message ?: UNAVAILABLE)
        } catch (e: RemoteException) {
            // its process ended meanwhile (a card was taken out); it starts again
            throw Refused(UNAVAILABLE)
        }
    }

    /**
     * Whether a command of the screen's keeps the sync's process (true), lets it go (false) or leaves it as it is
     * (null): it is kept while there is a folder and while one is being added.
     */
    internal fun keeping(method: String, folders: Boolean): Boolean? = when {
        folders -> true
        // the Sync screen asks this when it is only opened
        method == "sync_server" -> null
        // the screen of a new folder was left
        method == "sync_cancel_add" -> false
        else -> true
    }

    /** For the diagnostic report: states and counts. */
    fun diagnose(ctx: Context): String? {
        if (Build.VERSION.SDK_INT < MIN_SDK || !hasFolders(ctx)) return null
        return runCatching { tell(ctx, "diagnose").optString("value") }.getOrNull()
    }

    /** What the sync's process asks for: the way to the server and the settings, which only this process knows. */
    fun env(ctx: Context): JSONObject {
        val settings = TunnelSettings(ctx)
        val (url, proxy, _) = DiagReport.route(ctx)
        return JSONObject()
            .put("url", url)
            .put("proxy", proxy ?: JSONObject.NULL)
            .put("mobile", settings.syncMobile)
            .put("deviceId", settings.deviceId)
            .put("device", DeviceName.shown(ctx))
            .put("tailnetName", DeviceName.tailnet(ctx) ?: JSONObject.NULL)
    }

    private fun tell(ctx: Context, method: String, args: JSONObject = JSONObject()): JSONObject =
        Core.ask(ctx, Core.syncAuthority(ctx), method, args)

    /**
     * [dir]: `local/sync`, with the list of folders and the record of 「アプリの設定」, which is a folder too. A list
     * which cannot be read may hold folders.
     */
    internal fun hasFolders(dir: File): Boolean {
        if (File(dir, "app-settings.json").exists()) return true
        val list = File(dir, "folders.json")
        return list.exists() && runCatching { JSONObject(list.readText()).getJSONArray("folders").length() > 0 }.getOrDefault(true)
    }

    internal fun hasFolders(ctx: Context) = hasFolders(File(DataFolder.root(ctx.filesDir), "local/sync"))
}
