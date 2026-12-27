package dev.pinohub.hub.sync

import android.app.Service
import android.content.Intent
import android.os.Binder
import android.os.IBinder
import dev.pinohub.hub.Hub

/**
 * Keeps the sync's process: the core's process is bound to it while there is a sync folder ([SyncCore.keep]). The
 * folders start with it, also when the system starts it again after it ended it.
 */
class SyncService : Service() {
    override fun onCreate() {
        super.onCreate()
        Hub.init(this)
        SyncEngine.wake(this)
    }

    override fun onBind(intent: Intent?): IBinder = Binder()
}
