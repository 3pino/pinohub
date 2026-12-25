package dev.pinohub.probe

import android.app.Application
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.util.Log
import dev.pinohub.hub.copy.CopyFeature
import dev.pinohub.hub.copy.CopySettings
import dev.pinohub.hub.copy.CopyWatch

/** Stands in for the core's process: the same CopyFeature.init, and a foreground service that keeps it. */
class ProbeApp : Application() {
    override fun onCreate() {
        super.onCreate()
        CopyFeature.init(this)
        Log.i("CopyProbe", "process started")
    }
}

class ProbeService : Service() {
    override fun onBind(intent: Intent?) = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        getSystemService(NotificationManager::class.java)
            .createNotificationChannel(NotificationChannel("probe", "probe", NotificationManager.IMPORTANCE_LOW))
        val notification = Notification.Builder(this, "probe")
            .setSmallIcon(android.R.drawable.ic_menu_info_details)
            .setContentTitle("probe")
            .build()
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(1, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(1, notification)
        }
        return START_STICKY
    }
}

/** The settings switch and the status line, from adb. */
class ControlReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext
        val cmd = intent.getStringExtra("cmd")
        if (cmd == "on" || cmd == "off") {
            CopySettings(app).wanted = cmd == "on"
            CopyWatch.refresh(app)
        }
        Log.i("CopyProbe", "STATUS $cmd ${CopyWatch.describe(app)}")
    }
}
