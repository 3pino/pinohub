package dev.pinohub.hub.push

import android.content.Context
import android.net.Uri
import android.os.SystemClock
import java.util.concurrent.ConcurrentHashMap

/** Stand-in for the server calls: remembers what CopyReader would send, and when. */
object Clips {
    val sent = ConcurrentHashMap<String, Long>()

    fun sendText(ctx: Context, text: String, to: List<String>) {
        sent[text] = SystemClock.uptimeMillis()
    }

    fun sendFile(ctx: Context, uri: Uri, to: List<String>) {
        sent[uri.toString()] = SystemClock.uptimeMillis()
    }
}

object PushClient {
    fun http(): Any? = null
}
