package dev.pinohub.hub.copy

import android.app.Activity
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.widget.Toast
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R
import dev.pinohub.hub.push.Clips
import kotlin.concurrent.thread

/**
 * The copy button's tap: an invisible activity that comes to the front for a moment, since Android lets only
 * the app in front (with the focus) read the clipboard. It reads it once it has the focus, ends, and sends what
 * was there to the user's own devices (Pinohub Clip, as a PC's copy). The result is a toast.
 */
class CopySendActivity : Activity() {
    private var done = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Hub.init(this)
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus || done) return
        done = true
        val item = runCatching { getSystemService(ClipboardManager::class.java).primaryClip }
            .getOrNull()
            ?.takeIf { it.itemCount > 0 }
            ?.getItemAt(0)
        val uri = item?.uri
        val text = item?.text?.toString() ?: if (uri == null) item?.coerceToText(this)?.toString() else null
        finish()
        @Suppress("DEPRECATION")
        overridePendingTransition(0, 0)
        send(applicationContext, text, uri)
    }

    private fun send(ctx: Context, text: String?, uri: Uri?) {
        thread(name = "pinohub-copy-send") {
            val message = try {
                when {
                    !text.isNullOrBlank() -> {
                        Clips.sendText(ctx, text, emptyList())
                        ctx.getString(R.string.pinohub_copy_sent)
                    }
                    uri != null -> {
                        Clips.sendFile(ctx, uri, emptyList())
                        ctx.getString(R.string.pinohub_copy_sent)
                    }
                    else -> ctx.getString(R.string.pinohub_copy_nothing)
                }
            } catch (t: Throwable) {
                AppLog.w(TAG, "not sent: ${t.message ?: t.javaClass.simpleName}")
                t.message ?: ctx.getString(R.string.pinohub_copy_failed)
            }
            Handler(Looper.getMainLooper()).post { Toast.makeText(ctx, message, Toast.LENGTH_SHORT).show() }
        }
    }

    private companion object {
        const val TAG = "CopySend"
    }
}
