package dev.pinohub.hub.push

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R
import dev.pinohub.hub.sync.SyncCore
import dev.pinohub.hub.tunnel.TunnelSettings
import org.json.JSONObject
import kotlin.concurrent.thread

/**
 * pinohub's own messages from the server: a clip someone sent (a notification with ［コピー］ or
 * ［保存］; a text or a picture from the user's own other device goes on the clipboard instead), a clip taken
 * back, a change of a sync folder, and the test message.
 */
object Messages {
    private const val TAG = "Messages"
    internal const val CHANNEL = "pinohub-clips"

    fun handle(ctx: Context, m: PushProtocol.Incoming.Msg): String = when (m.data.optString("type")) {
        "test" -> {
            notify(ctx, "test".hashCode(), ctx.getString(R.string.pinohub_test_title), ctx.getString(R.string.pinohub_test_text))
            "test shown"
        }
        "clip" -> clip(ctx, m.data.optJSONObject("clip") ?: JSONObject())
        "clip_deleted" -> {
            cancel(ctx, m.data.optString("id"))
            "clip removed"
        }
        "sync" -> {
            SyncCore.wake(ctx, m.data.optString("folder").ifEmpty { null })
            "sync asked"
        }
        else -> "ignored"
    }

    private fun clip(ctx: Context, c: JSONObject): String {
        val clip = Clip.of(c) ?: return "bad clip"
        // Sent from this device: nothing to tell
        if (clip.fromDevice == TunnelSettings(ctx).deviceId) return "own clip"
        // A text or a picture from another of the user's devices: on the clipboard, with no notification
        if (isSynced(clip, PushClient.login)) {
            // Numbered now, in the order the clips come: the last one stays, however long each takes to read
            val number = Clips.copies.next()
            thread(name = "pinohub-clip-sync") {
                runCatching { Clips.copy(ctx, clip, number) }
                    .onFailure {
                        AppLog.w(TAG, "clip ${clip.id}: not copied (${it.javaClass.simpleName})")
                        // A picture which could not be read is told of, with ［保存］
                        if (clip.kind == "image") show(ctx, clip, c)
                    }
            }
            return "clip copied"
        }
        if (clip.kind == "text" && clip.text == null) {
            // A large text does not come with the message: it is read, so that it shows as a small one does
            thread(name = "pinohub-clip-text") {
                val text = runCatching { Clips.text(ctx, clip.id) }
                    .onFailure { AppLog.w(TAG, "clip ${clip.id}: text not read (${it.javaClass.simpleName})") }
                    .getOrNull()
                show(ctx, clip.copy(text = text), c)
            }
        } else {
            show(ctx, clip, c)
        }
        return "clip shown"
    }

    /** The notification of a clip; [c] is the message's clip, which its button acts on. */
    private fun show(ctx: Context, clip: Clip, c: JSONObject) {
        val title = if (clip.from == PushClient.login) {
            // The user's other device: by its name when the server says it
            if (clip.fromDeviceName.isEmpty()) {
                ctx.getString(R.string.pinohub_clip_from_self)
            } else {
                ctx.getString(R.string.pinohub_clip_from, clip.fromDeviceName)
            }
        } else {
            ctx.getString(R.string.pinohub_clip_from, clip.fromName)
        }
        val text = when {
            clip.kind == "text" -> clip.text?.take(500) ?: ctx.getString(R.string.pinohub_clip_text)
            clip.name.isNotEmpty() -> clip.name
            clip.kind == "image" -> ctx.getString(R.string.pinohub_clip_image)
            else -> ctx.getString(R.string.pinohub_clip_file)
        }
        val action = if (clip.kind == "text") ClipActions.ACTION_COPY else ClipActions.ACTION_SAVE
        val label = if (clip.kind == "text") R.string.pinohub_clip_copy else R.string.pinohub_clip_save
        val pending = PendingIntent.getBroadcast(
            ctx,
            clip.id.hashCode(),
            Intent(ctx, ClipActions::class.java).setAction(action).putExtra(ClipActions.EXTRA_CLIP, c.toString()),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val n = builder(ctx, title, text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .addAction(Notification.Action.Builder(null, ctx.getString(label), pending).build())
            .build()
        manager(ctx).notify(notificationId(clip.id), n)
    }

    /**
     * A text or a picture from the same user (another of their devices): Pinohub Clip keeps the clipboards in step.
     * A picture of any type goes there, as the address of its file.
     */
    fun isSynced(clip: Clip, login: String?): Boolean =
        !login.isNullOrEmpty() && clip.from == login && (clip.kind == "text" || clip.kind == "image")

    fun notificationId(clipId: String): Int = 2000 + (clipId.hashCode() and 0x7ffffff)

    fun cancel(ctx: Context, clipId: String) {
        if (clipId.isNotEmpty()) manager(ctx).cancel(notificationId(clipId))
    }

    /** A plain notification in the clips' channel (tapping opens pinohub). */
    fun notify(ctx: Context, id: Int, title: String, text: String) {
        manager(ctx).notify(id, builder(ctx, title, text).build())
    }

    internal fun ensureChannel(ctx: Context): NotificationManager = manager(ctx).also {
        it.createNotificationChannel(
            NotificationChannel(CHANNEL, ctx.getString(R.string.pinohub_channel_clips), NotificationManager.IMPORTANCE_DEFAULT),
        )
    }

    fun builder(ctx: Context, title: String, text: String): Notification.Builder {
        ensureChannel(ctx)
        val b = Notification.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.pinohub_ic_stat)
            .setContentTitle(title)
            .setContentText(text)
            .setAutoCancel(true)
        Hub.launchIntent()?.let {
            b.setContentIntent(PendingIntent.getActivity(ctx, 0, it, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT))
        }
        return b
    }

    private fun manager(ctx: Context) = ctx.getSystemService(NotificationManager::class.java)
}

/** A clip as the server describes it (pino-works-server, crates/pinohub/src/clips.rs). */
data class Clip(
    val id: String,
    val from: String,
    val fromName: String,
    val fromDevice: String?,
    /** The sending device's name (empty from a server that does not say). */
    val fromDeviceName: String = "",
    val kind: String,
    val mime: String,
    val name: String,
    val size: Long,
    val text: String?,
) {
    companion object {
        fun of(o: JSONObject): Clip? {
            val id = o.optString("id").takeIf { it.isNotEmpty() } ?: return null
            return Clip(
                id = id,
                from = o.optString("from"),
                fromName = o.optString("fromName").ifEmpty { o.optString("from") },
                fromDevice = o.optString("fromDevice").takeIf { it.isNotEmpty() && !o.isNull("fromDevice") },
                fromDeviceName = o.optString("fromDeviceName"),
                kind = o.optString("kind"),
                mime = o.optString("mime").ifEmpty { "application/octet-stream" },
                name = o.optString("name"),
                size = o.optLong("size"),
                text = if (o.has("text") && !o.isNull("text")) o.optString("text") else null,
            )
        }
    }
}
