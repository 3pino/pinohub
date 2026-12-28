package dev.pinohub.hub.push

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import org.json.JSONObject
import kotlin.concurrent.thread

/** The buttons of a clip's notification: copy a text, save a file to Download/pinohub-clip. */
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
                // Not its message: it can name the saved file
                AppLog.w(TAG, "clip ${clip.id}: ${t.javaClass.simpleName}")
                Messages.notify(ctx, Messages.notificationId(clip.id), ctx.getString(R.string.pinohub_clip_failed), t.message ?: "")
            } finally {
                done.finish()
            }
        }
    }

    private fun copy(ctx: Context, clip: Clip) {
        Clips.copy(ctx, clip)
        Messages.cancel(ctx, clip.id)
    }

    private fun save(ctx: Context, clip: Clip) {
        val path = Clips.save(ctx, clip)
        Messages.notify(ctx, Messages.notificationId(clip.id), ctx.getString(R.string.pinohub_clip_saved), path)
    }

    companion object {
        private const val TAG = "ClipActions"
        const val ACTION_COPY = "dev.pinohub.hub.CLIP_COPY"
        const val ACTION_SAVE = "dev.pinohub.hub.CLIP_SAVE"
        const val EXTRA_CLIP = "clip"
    }
}
