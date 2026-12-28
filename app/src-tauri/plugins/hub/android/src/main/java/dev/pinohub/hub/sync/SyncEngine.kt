package dev.pinohub.hub.sync

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Environment
import android.os.PowerManager
import android.os.storage.StorageManager
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.core.Core
import dev.pinohub.hub.data.DataFolder
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Pinohub Sync's engine, in a process of its own, `:sync` (development/sync.md, 「Android の Pinohub」). It is the app's
 * Rust, loaded only while there is a sync folder or one is being added, and then told of everything after which the
 * folders may differ: a push and a new connection to the server (from the core's process, [SyncCore]), another network,
 * a card which was put in or is being taken out, and a job which the system runs now and then.
 *
 * Android ends a process which has a file open on a card that is taken out. The VPN, the connection to the server and
 * the notifications are in the core's process, which that leaves alone. What only the core knows (the route to the
 * server, and the settings: SharedPreferences are not shared between processes) is asked of it.
 */
internal object SyncEngine {
    private const val TAG = "Sync"

    const val RUN = 0
    const val NO_ACCESS = 1
    const val WAIT = 2

    /** As long as the system lets a job run: the device is not kept awake longer for one sync. */
    private const val AWAKE_MS = 10 * 60 * 1000L

    private val waking = Executors.newSingleThreadExecutor { r -> Thread(r, "pinohub-sync-wake").apply { isDaemon = true } }
    private val waiting = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-sync-wait").apply { isDaemon = true } }
    private val telling = Executors.newSingleThreadExecutor { r -> Thread(r, "pinohub-sync-tell").apply { isDaemon = true } }

    @Volatile
    private var started = false

    @Volatile
    private var network: SyncNetwork? = null

    /** The last answer of [gate] held the folders back. */
    @Volatile
    private var held = false

    /** 「モバイル通信でも同期」, as the core said it last. */
    @Volatile
    private var mobile = false

    /** What the core was told last of keeping this process; null: nothing. */
    private var kept: Boolean? = null

    /** [wakeNow] from a thread which must not wait. */
    fun wake(ctx: Context, done: () -> Unit = {}) = waking.execute { wakeNow(ctx, null, done) }

    /**
     * Something happened after which the folders (or one, by its id) may differ. [done] runs once the sync has ended;
     * until then the device is kept awake. Returns once the sync is asked for. Blocks.
     */
    fun wakeNow(ctx: Context, folder: String? = null, done: () -> Unit = {}) {
        val app = ctx.applicationContext
        if (Build.VERSION.SDK_INT < SyncCore.MIN_SDK) return done()
        if (!SyncCore.hasFolders(app)) {
            SyncJob.schedule(app, false)
            return done()
        }
        // A new start synchronises by itself; the wait is for that one then. A running one asks the core what changed
        if (started) runCatching { names(env(app)) } else if (!start(app)) return done()
        val lock = app.getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "pinohub:sync")
        lock.setReferenceCounted(false)
        lock.acquire(AWAKE_MS)
        waiting.execute {
            try {
                ask("sync_wait", JSONObject().put("id", folder ?: JSONObject.NULL))
            } catch (e: Exception) {
                AppLog.w(TAG, "a sync could not be asked for (${e.javaClass.simpleName})", change = true)
            } finally {
                if (lock.isHeld) lock.release()
                done()
            }
        }
    }

    /** The screen's commands, as the core passes them on. Throws [SyncCore.Refused] with what the screen says. Blocks. */
    fun call(ctx: Context, method: String, args: JSONObject): Any {
        val app = ctx.applicationContext
        if (!start(app)) throw SyncCore.Refused("同期を開始できません")
        // The permission was granted or the network changed while nothing told of it
        if (method == "sync_status" && held && gate() == RUN) wake(app)
        return ask(method, args)
    }

    /** For the diagnostic report: states and counts. */
    fun diagnose(): String? = if (started) runCatching { ask("diagnose", JSONObject()) as? String }.getOrNull() else null

    private fun ask(method: String, args: JSONObject): Any {
        val answer = JSONObject(SyncNative.call(method, args.toString()))
        if (answer.has("error")) throw SyncCore.Refused(answer.getString("error"))
        return answer.opt("ok") ?: JSONObject.NULL
    }

    /** The engine goes by the device's name as the core has it now: it may have been renamed. */
    private fun names(env: JSONObject) {
        ask("sync_names", JSONObject().put("device", env.getString("device")).put("tailnetName", env.get("tailnetName")))
    }

    /** What the core knows now: `{ url, proxy, mobile, deviceId, device, tailnetName }`. */
    fun env(ctx: Context): JSONObject =
        Core.ask(ctx, Core.authority(ctx), "sync_env").also { mobile = it.getBoolean("mobile") }

    /** 0: synchronise; 1: the access to all files is not granted; 2: wait (a metered network). */
    fun gate(): Int {
        val answer = when {
            Build.VERSION.SDK_INT < SyncCore.MIN_SDK || !Environment.isExternalStorageManager() -> NO_ACCESS
            !mobile && network?.metered() != false -> WAIT
            else -> RUN
        }
        held = answer != RUN
        return answer
    }

    /** Whether the storage of [path] is there and not being taken out. */
    fun mounted(path: String): Boolean {
        val state = Environment.getExternalStorageState(File(path))
        return state == Environment.MEDIA_MOUNTED || state == Environment.MEDIA_MOUNTED_READ_ONLY
    }

    /** What the engine says of the folders: the job, and the core's hold of this process, are there while there is one. */
    fun folders(ctx: Context, count: Int) {
        val any = count > 0
        SyncJob.schedule(ctx, any)
        synchronized(telling) {
            // Let go only after the last folder went: before the first one, the screen is adding it
            if (kept == any || (!any && kept == null)) return
            kept = any
        }
        telling.execute {
            runCatching { Core.ask(ctx, Core.authority(ctx), "sync_keep", JSONObject().put("on", any)) }
                .onFailure { AppLog.w(TAG, "the core was not told of the folders (${it.javaClass.simpleName})", change = true) }
        }
    }

    @Synchronized
    private fun start(ctx: Context): Boolean {
        if (started) return true
        return runCatching {
            System.loadLibrary("pinohub_app_lib")
            val env = env(ctx)
            network = SyncNetwork(Hub.connectivity) { wake(ctx) }.also { it.start() }
            SyncNative.start(config(ctx, env).toString(), SyncBridge(ctx))
            // A card which was put in, or is being taken out: its folders come back, or stop
            ctx.registerReceiver(
                object : BroadcastReceiver() {
                    override fun onReceive(context: Context, intent: Intent) {
                        wake(ctx)
                    }
                },
                IntentFilter(Intent.ACTION_MEDIA_MOUNTED).apply {
                    addAction(Intent.ACTION_MEDIA_EJECT)
                    addDataScheme("file")
                },
            )
            started = true
            true
        }.getOrElse {
            AppLog.e(TAG, "the sync could not start", it, withMessage = true)
            false
        }
    }

    private fun config(ctx: Context, env: JSONObject): JSONObject {
        @Suppress("DEPRECATION")
        val home = Environment.getExternalStorageDirectory()
        @Suppress("DEPRECATION")
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val private = JSONArray().put(ctx.dataDir.path).put(File(home, ".3pino-works").path)
        if (Build.VERSION.SDK_INT >= SyncCore.MIN_SDK) {
            // What the system keeps for each app, on every storage
            ctx.getSystemService(StorageManager::class.java).storageVolumes
                .mapNotNull { it.directory }
                .forEach { private.put(File(it, "Android").path) }
        }
        return JSONObject()
            .put("dir", File(DataFolder.root(ctx.filesDir), "local/sync").path)
            .put("device", env.getString("device"))
            .put("tailnetName", env.get("tailnetName"))
            .put("deviceId", env.getString("deviceId"))
            .put("home", home.path)
            .put("documents", documents.path)
            .put("private", private)
    }
}
