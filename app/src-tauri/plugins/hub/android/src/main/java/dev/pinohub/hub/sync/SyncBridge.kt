package dev.pinohub.hub.sync

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R

/** What the Rust asks of Android. Called by name from its threads (src-tauri/src/sync/android.rs): must not throw. */
internal class SyncBridge(private val context: Context) {
    /** The server's address and the proxy to reach it through (the service's, while it runs). */
    fun route(): String = runCatching { SyncEngine.env(context).toString() }.getOrDefault("{}")

    /** The apps of 「アプリの設定」 to synchronise, and those to be updated first ([SyncApps]). */
    fun apps(): String = runCatching { SyncApps.said { Companions.versionName(context, it) }.toString() }.getOrDefault("{}")

    /** 0: synchronise; 1: the access to all files is not granted; 2: wait (a metered network). */
    fun gate(): Int = runCatching { SyncEngine.gate() }.getOrDefault(SyncEngine.WAIT)

    /** Whether the storage of [path] is there and not being taken out. */
    fun mounted(path: String): Boolean = runCatching { SyncEngine.mounted(path) }.getOrDefault(false)

    /** Something the screen shows changed; [folders]: how many sync folders there are. */
    fun changed(folders: Int) {
        runCatching { SyncEngine.folders(context, folders) }
    }

    fun tell(body: String) {
        runCatching {
            val manager = context.getSystemService(NotificationManager::class.java)
            manager.createNotificationChannel(
                NotificationChannel(CHANNEL, context.getString(R.string.pinohub_channel_sync), NotificationManager.IMPORTANCE_DEFAULT),
            )
            val builder = Notification.Builder(context, CHANNEL)
                .setSmallIcon(R.drawable.pinohub_ic_stat)
                .setContentTitle(context.getString(R.string.pinohub_sync_title))
                .setContentText(body)
                .setStyle(Notification.BigTextStyle().bigText(body))
                .setAutoCancel(true)
            Hub.launchIntent()?.let {
                builder.setContentIntent(
                    PendingIntent.getActivity(context, 0, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
                )
            }
            manager.notify(CHANNEL, body.hashCode(), builder.build())
        }
    }

    /** A line of the engine's: states and errors, never names or paths. */
    fun log(warn: Boolean, line: String) {
        if (warn) AppLog.w(TAG, line) else AppLog.i(TAG, line)
    }

    private companion object {
        const val TAG = "Sync"
        const val CHANNEL = "pinohub-sync"
    }
}
