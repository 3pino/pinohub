package dev.pinohub.hub.sync

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Environment
import android.os.PowerManager
import android.os.storage.StorageManager
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.data.DataFolder
import dev.pinohub.hub.tunnel.TunnelSettings
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Pinohub Sync in the core's process (development/sync.md, 「Android の Pinohub」). The engine is the app's Rust, which
 * runs here and not in the screen's process, so that the folders stay in step while the screen is closed. It is loaded
 * only while there is a sync folder or one is being added, and then told of everything after which the folders may
 * differ: a push, a new connection to the server, another network, a card which was put in, and a job which the system
 * runs now and then.
 */
object SyncCore {
    private const val TAG = "Sync"

    /** Android 11: 「すべてのファイルへのアクセス」, without which other apps' files cannot be seen. */
    const val MIN_SDK = 30

    const val RUN = 0
    const val NO_ACCESS = 1
    const val WAIT = 2

    /** Recovery's job is 0x706e, the permissions' 0x7070. */
    private const val JOB_ID = 0x7071

    /** The shortest period the system takes. */
    private const val PERIOD_MS = 15 * 60 * 1000L

    /** As long as the system lets a job run: the device is not kept awake longer for one sync. */
    private const val AWAKE_MS = 10 * 60 * 1000L

    /** A failure meant for the screen: its message is shown, nothing is logged. */
    class Refused(message: String) : Exception(message)

    private val waking = Executors.newSingleThreadExecutor { r -> Thread(r, "pinohub-sync-wake").apply { isDaemon = true } }
    private val waiting = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-sync-wait").apply { isDaemon = true } }

    @Volatile
    private var started = false

    @Volatile
    private var network: SyncNetwork? = null

    /** The last answer of [gate] held the folders back. */
    @Volatile
    private var held = false

    /** At the start of the core's process (and so after a reboot and an update): the folders synchronise again. */
    fun resume(ctx: Context) = wake(ctx)

    /**
     * Something happened after which the folders (or one, by its id) may differ. [done] runs once the sync has ended;
     * until then the device is kept awake.
     */
    fun wake(ctx: Context, folder: String? = null, done: () -> Unit = {}) {
        val app = ctx.applicationContext
        if (Build.VERSION.SDK_INT < MIN_SDK) return done()
        waking.execute {
            // A new start synchronises by itself; the wait is for that one then
            if (!hasFolders(app) || !start(app)) {
                schedule(app, false)
                return@execute done()
            }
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
            "sync_status" -> if (!started && !hasFolders(app)) {
                return JSONObject().put("folders", JSONArray()).put("attention", 0).put("unreadable", false)
            }
        }
        if (!start(app)) throw Refused("同期を開始できません")
        // The permission was granted or the network changed while nothing told of it
        if (method == "sync_status" && held && gate(app) == RUN) wake(app)
        return ask(method, args)
    }

    /** For the diagnostic report: states and counts. */
    fun diagnose(): String? = if (started) runCatching { ask("diagnose", JSONObject()) as? String }.getOrNull() else null

    private fun ask(method: String, args: JSONObject): Any {
        val answer = JSONObject(SyncNative.call(method, args.toString()))
        if (answer.has("error")) throw Refused(answer.getString("error"))
        return answer.opt("ok") ?: JSONObject.NULL
    }

    internal fun gate(ctx: Context): Int {
        val answer = when {
            Build.VERSION.SDK_INT < MIN_SDK || !Environment.isExternalStorageManager() -> NO_ACCESS
            !TunnelSettings(ctx).syncMobile && network?.metered() != false -> WAIT
            else -> RUN
        }
        held = answer != RUN
        return answer
    }

    /** What the engine says of the folders: the job and nothing else stays without one. */
    internal fun folders(ctx: Context, count: Int) = schedule(ctx, count > 0)

    private fun schedule(ctx: Context, wanted: Boolean) {
        runCatching {
            val scheduler = ctx.getSystemService(JobScheduler::class.java) ?: return
            if (!wanted) return scheduler.cancel(JOB_ID)
            if (scheduler.getPendingJob(JOB_ID)?.intervalMillis == PERIOD_MS) return
            val job = JobInfo.Builder(JOB_ID, ComponentName(ctx, SyncJob::class.java))
                .setPeriodic(PERIOD_MS)
                .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                .setPersisted(true)
                .build()
            scheduler.schedule(job)
        }.onFailure { AppLog.w(TAG, "could not schedule the job", it) }
    }

    private fun syncDir(ctx: Context) = File(DataFolder.root(ctx.filesDir), "local/sync")

    /** A list which cannot be read may hold folders. */
    internal fun hasFolders(list: File): Boolean =
        list.exists() && runCatching { JSONObject(list.readText()).getJSONArray("folders").length() > 0 }.getOrDefault(true)

    private fun hasFolders(ctx: Context) = hasFolders(File(syncDir(ctx), "folders.json"))

    @Synchronized
    private fun start(ctx: Context): Boolean {
        if (started) return true
        return runCatching {
            System.loadLibrary("pinohub_app_lib")
            network = SyncNetwork(Hub.connectivity) { wake(ctx) }.also { it.start() }
            SyncNative.start(config(ctx).toString(), SyncBridge(ctx))
            // A card which was put back: its folders are there again
            ctx.registerReceiver(
                object : BroadcastReceiver() {
                    override fun onReceive(context: Context, intent: Intent) = wake(context)
                },
                IntentFilter(Intent.ACTION_MEDIA_MOUNTED).apply { addDataScheme("file") },
            )
            started = true
            true
        }.getOrElse {
            AppLog.e(TAG, "the sync could not start", it, withMessage = true)
            false
        }
    }

    private fun config(ctx: Context): JSONObject {
        @Suppress("DEPRECATION")
        val home = Environment.getExternalStorageDirectory()
        @Suppress("DEPRECATION")
        val documents = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
        val private = JSONArray().put(ctx.dataDir.path).put(File(home, ".3pino-works").path)
        if (Build.VERSION.SDK_INT >= MIN_SDK) {
            // What the system keeps for each app, on every storage
            ctx.getSystemService(StorageManager::class.java).storageVolumes
                .mapNotNull { it.directory }
                .forEach { private.put(File(it, "Android").path) }
        }
        return JSONObject()
            .put("dir", syncDir(ctx).path)
            .put("device", Build.MODEL ?: "Android")
            .put("deviceId", TunnelSettings(ctx).deviceId)
            .put("home", home.path)
            .put("documents", documents.path)
            .put("private", private)
    }
}
