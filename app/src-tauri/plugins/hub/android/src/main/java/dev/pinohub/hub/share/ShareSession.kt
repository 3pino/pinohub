package dev.pinohub.hub.share

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.os.Handler
import android.os.Looper
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import java.util.concurrent.Executors

/**
 * What one source does to this device (development/share.md). It takes the source's lines ([line]) and answers
 * through [reply]. The virtual devices are made when the input first comes here and stay until [close]: making a
 * keyboard makes Android make the activity in front again. The strip which watches for the way back is there only
 * while the input is here.
 *
 * [name] is the source's, as the tailnet calls it. [revoke] is the notification's button, null for none.
 * [reply] must not block. There is one of these at a time: the service at the edge is shared.
 */
class ShareSession(
    context: Context,
    private val name: String,
    private val reply: (String) -> Unit,
    private val revoke: PendingIntent?,
) {
    private val ctx = context.applicationContext
    private val main = Handler(Looper.getMainLooper())
    private val settings = Executors.newSingleThreadExecutor { Thread(it, "pinohub-share-setting") }

    private var devices: VirtualDevices? = null

    /** The edge the cursor came in at, while the input is here. */
    private var side: String? = null

    /** The cursor is inside the screen: the strip may watch. */
    private var inside = false
    private val buttons = HashSet<String>()
    private var closed = false

    /** The input is here. */
    val active: Boolean
        @Synchronized get() = side != null

    /** Gives the input back, when this device cannot be controlled any more. */
    @Synchronized
    fun takeBack() {
        if (side == null) return
        leave()
        reply("back")
    }

    @Synchronized
    fun line(line: String) {
        if (closed) return
        val words = line.split(' ')
        when (words[0]) {
            "enter" -> enter(words.getOrNull(1) ?: return, line)
            "leave" -> leave()
            "btn" -> {
                if (side == null) return
                val button = words.getOrNull(1) ?: return
                if (words.getOrNull(2) == "1") buttons.add(button) else buttons.remove(button)
                devices?.send(line)
            }
            "layout", "key", "move", "wheel" -> if (side != null) devices?.send(line)
        }
    }

    private fun enter(edge: String, line: String) {
        side = edge
        inside = false
        buttons.clear()
        val made = devices ?: newDevices().also {
            devices = it
            serviceOn()
        }
        made.send(line)
        notify(true)
    }

    private fun newDevices() = VirtualDevices(ctx, onLine = ::said, onClosed = ::lost)

    @Synchronized
    private fun said(from: VirtualDevices, line: String) {
        if (from !== devices) return
        if (line == "entered") {
            inside = true
            watch()
        } else if (line.startsWith("error ")) {
            AppLog.w(TAG, "virtual input: $line")
        }
    }

    /** The process of the devices ended by itself (Shizuku stopped): the input goes back. */
    @Synchronized
    private fun lost(from: VirtualDevices) {
        if (from !== devices || closed) return
        devices = null
        if (side != null) {
            leave()
            reply("back")
        }
        reply("state shizuku")
    }

    private fun serviceOn() {
        EdgeService.connected = { synchronized(this) { watch() } }
        if (EdgeService.instance != null) return
        settings.execute {
            if (!AccessibilitySetting.set(ctx, true)) AppLog.w(TAG, "the accessibility service could not be turned on")
        }
    }

    /** Both the cursor and the service are there: a moment later, what was sent to the cursor has arrived. */
    private fun watch() {
        val edge = side?.takeIf { inside } ?: return
        main.postDelayed({
            synchronized(this) {
                if (side == edge && inside) EdgeService.instance?.watch(edge, ::reached)
            }
        }, SETTLE_MS)
    }

    @Synchronized
    private fun reached() {
        // A drag to the edge stays
        if (side == null || buttons.isNotEmpty()) return
        leave()
        reply("back")
    }

    private fun leave() {
        if (side == null) return
        side = null
        inside = false
        buttons.clear()
        EdgeService.instance?.unwatch()
        devices?.send("leave")
        notify(false)
    }

    /** The source is gone: nothing of it stays. */
    @Synchronized
    fun close() {
        if (closed) return
        leave()
        closed = true
        devices?.close()
        devices = null
        EdgeService.connected = null
        settings.execute { AccessibilitySetting.set(ctx, false) }
        settings.shutdown()
    }

    private fun notify(controlled: Boolean) {
        val manager = ctx.getSystemService(NotificationManager::class.java)
        if (!controlled) {
            manager.cancel(TAG, NOTIFICATION)
            return
        }
        manager.createNotificationChannel(
            NotificationChannel(CHANNEL, ctx.getString(R.string.pinohub_channel_share), NotificationManager.IMPORTANCE_LOW),
        )
        val builder = Notification.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.pinohub_ic_stat)
            .setContentTitle(ctx.getString(R.string.pinohub_share_controlled, name))
            .setOngoing(true)
        if (revoke != null) {
            builder.addAction(Notification.Action.Builder(null, ctx.getString(R.string.pinohub_share_revoke), revoke).build())
        }
        runCatching { manager.notify(TAG, NOTIFICATION, builder.build()) }
    }

    private companion object {
        const val TAG = "Share"
        const val CHANNEL = "pinohub-share"
        const val NOTIFICATION = 1

        /** For the events of the virtual mouse to reach the screen before the strip is added. */
        const val SETTLE_MS = 100L
    }
}
