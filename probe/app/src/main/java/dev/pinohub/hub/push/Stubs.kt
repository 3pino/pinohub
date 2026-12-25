package dev.pinohub.hub.push

import android.content.Context
import android.net.Uri
import android.util.Log

/** Stand-in for the server calls: says what CopyReader would send. */
object Clips {
    fun sendText(ctx: Context, text: String, to: List<String>) {
        Log.i("CopyProbe", "SENT $text")
    }

    fun sendFile(ctx: Context, uri: Uri, to: List<String>) {
        Log.i("CopyProbe", "SENT-FILE $uri")
    }
}

object PushClient {
    fun http(): Any? = null
}
