package dev.pinohub.hub.display

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Bundle
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R

/**
 * The notification that asks whether this device is to be a PC's extra screen (development/display.md). The PC causes it:
 * when a device with USB debugging is joined to it, the PC makes the line to itself reachable here (`adb reverse`)
 * and sends [OfferReceiver] its port with `adb shell am broadcast`. Tapping it opens the screen's dialog
 * ([OfferActivity]). It goes away when the cable is taken out (the line to the PC ends: [DisplayControl]), when the
 * extra screen opens, and after a while.
 *
 * The PC also sends the port, without a notification, for a device that was joined before Pinohub began there:
 * the line is what the dialog needs.
 */
object DisplayOffer {
    private const val TAG = "DisplayOffer"
    const val CHANNEL = "pinohub-display"
    private const val ID = 3001
    private const val TIMEOUT_MS = 10 * 60 * 1000L

    fun show(ctx: Context, port: Int, notify: Boolean) {
        val app = ctx.applicationContext
        // The line first: an offer that cannot be answered is not made
        val joined = DisplayControl.offered(port) { cancel(app) }
        if (!joined) {
            AppLog.w(TAG, "the PC's port $port cannot be reached")
            return
        }
        if (!notify) return
        val manager = app.getSystemService(NotificationManager::class.java)
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, app.getString(R.string.pinohub_channel_display), NotificationManager.IMPORTANCE_HIGH),
        )
        val open = PendingIntent.getActivity(
            app,
            0,
            Intent(app, OfferActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val notification = Notification.Builder(app, CHANNEL)
            .setSmallIcon(R.drawable.pinohub_ic_stat)
            .setContentTitle(app.getString(R.string.pinohub_display_title))
            .setContentText(app.getString(R.string.pinohub_display_offer))
            .setContentIntent(open)
            .setAutoCancel(true)
            .setCategory(Notification.CATEGORY_RECOMMENDATION)
            .setTimeoutAfter(TIMEOUT_MS)
            .build()
        manager.notify(ID, notification)
    }

    fun cancel(ctx: Context) {
        ctx.applicationContext.getSystemService(NotificationManager::class.java).cancel(ID)
    }
}

/**
 * The PC's word that a device with USB debugging is joined to it. Only the shell can send it (`DUMP`): an app
 * cannot make Pinohub say this.
 */
class OfferReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Hub.init(context)
        val port = intent.getIntExtra(EXTRA_CONTROL, 0)
        val notify = intent.getBooleanExtra(EXTRA_NOTIFY, true)
        if (port <= 0) return
        // The line to the PC is made on a thread of its own: a receiver must not wait
        val pending = goAsync()
        Thread({
            try {
                DisplayOffer.show(context, port, notify)
            } catch (t: Throwable) {
                AppLog.w("OfferReceiver", "the offer failed: ${t.message}")
            } finally {
                pending.finish()
            }
        }, "display-offer").start()
    }

    companion object {
        const val EXTRA_CONTROL = "control"
        const val EXTRA_NOTIFY = "notify"
    }
}

/** What the notification opens: Pinohub, with a note that its screen is to open the dialog. Nothing is shown here. */
class OfferActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Hub.init(this)
        DisplayControl.requestOpen()
        Hub.launchIntent()?.let { startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)) }
        finish()
    }
}
