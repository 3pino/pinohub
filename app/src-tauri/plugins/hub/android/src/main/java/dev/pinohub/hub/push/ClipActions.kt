package dev.pinohub.hub.push

import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Downloads
import dev.pinohub.hub.R
import okhttp3.Request
import org.json.JSONObject
import kotlin.concurrent.thread

/** The buttons of a clip's notification: copy a text, save a file to Download/pinohub. */
class ClipActions : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val clip = intent.getStringExtra(EXTRA_CLIP)?.let { runCatching { Clip.of(JSONObject(it)) }.getOrNull() } ?: return
        val ctx = context.applicationContext
        val done = goAsync()
        thread(name = "pinohub-clip") {
            try {
                when (intent.action) {
                    ACTION_COPY -> copy(ctx, clip)
                    ACTION_SAVE -> save(ctx, clip)
                }
            } catch (t: Throwable) {
                AppLog.w(TAG, "clip ${clip.id}: ${t.message}")
                Messages.notify(ctx, Messages.notificationId(clip.id), ctx.getString(R.string.pinohub_clip_failed), t.message ?: "")
            } finally {
                done.finish()
            }
        }
    }

    private fun copy(ctx: Context, clip: Clip) {
        val text = clip.text ?: String(download(clip), Charsets.UTF_8)
        ctx.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("pinohub", text))
        Messages.cancel(ctx, clip.id)
    }

    private fun save(ctx: Context, clip: Clip) {
        val (client, server) = PushClient.http() ?: error(ctx.getString(R.string.pinohub_clip_offline))
        val request = Request.Builder().url(PushProtocol.apiUrl(server, "clips/${clip.id}/data")).build()
        val name = clip.name.ifEmpty { clip.id }
        val saved = client.newCall(request).execute().use { res ->
            if (!res.isSuccessful) error(ctx.getString(R.string.pinohub_clip_gone))
            val body = res.body ?: error(ctx.getString(R.string.pinohub_clip_gone))
            Downloads.save(ctx, name, clip.mime) { out -> body.byteStream().copyTo(out) }
        }
        Messages.notify(ctx, Messages.notificationId(clip.id), ctx.getString(R.string.pinohub_clip_saved), saved.path)
    }

    private fun download(clip: Clip): ByteArray {
        val (client, server) = PushClient.http() ?: error("offline")
        val request = Request.Builder().url(PushProtocol.apiUrl(server, "clips/${clip.id}/data")).build()
        return client.newCall(request).execute().use { res ->
            if (!res.isSuccessful) error("HTTP ${res.code}")
            res.body?.bytes() ?: error("empty")
        }
    }

    companion object {
        private const val TAG = "ClipActions"
        const val ACTION_COPY = "dev.pinohub.hub.CLIP_COPY"
        const val ACTION_SAVE = "dev.pinohub.hub.CLIP_SAVE"
        const val EXTRA_CLIP = "clip"
    }
}
