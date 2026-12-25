package dev.pinohub.hub.push

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

/**
 * What another app shared to pinohub (its "share" menu), waiting for the clips screen: a text, or files
 * copied into pinohub's cache (the sharing app's permission to read them does not outlive the share).
 * Nothing is sent from here: the screen asks who it goes to.
 */
object ShareRequest {
    private const val PREFS = "pinohub-share"
    private const val KEY = "pending"

    data class Item(val path: String, val name: String, val mime: String, val size: Long)

    data class Pending(val text: String?, val files: List<Item>) {
        fun toJson(): JSONObject = JSONObject()
            .put("text", text ?: JSONObject.NULL)
            .put("files", JSONArray(files.map { JSONObject().put("path", it.path).put("name", it.name).put("mime", it.mime).put("size", it.size) }))

        companion object {
            fun of(o: JSONObject): Pending {
                val files = o.optJSONArray("files") ?: JSONArray()
                return Pending(
                    if (o.isNull("text")) null else o.optString("text"),
                    (0 until files.length()).map { i ->
                        val f = files.getJSONObject(i)
                        Item(f.getString("path"), f.optString("name"), f.optString("mime"), f.optLong("size"))
                    },
                )
            }
        }
    }

    fun dir(ctx: Context) = File(ctx.cacheDir, "share")

    fun peek(ctx: Context): Pending? =
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString(KEY, null)
            ?.let { runCatching { Pending.of(JSONObject(it)) }.getOrNull() }

    /** Replaces what waits (a new share drops the one before). */
    fun store(ctx: Context, pending: Pending) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, pending.toJson().toString()).apply()
    }

    /** Forgets what waits and its copies. */
    fun clear(ctx: Context) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().remove(KEY).apply()
        dir(ctx).deleteRecursively()
    }

    /** The text and the files of a share intent (`SEND` or `SEND_MULTIPLE`). */
    fun read(intent: Intent): Pair<String?, List<Uri>> {
        val text = intent.getStringExtra(Intent.EXTRA_TEXT)?.takeIf { it.isNotEmpty() }
        val uris: List<Uri> = when (intent.action) {
            Intent.ACTION_SEND -> listOfNotNull(stream(intent))
            Intent.ACTION_SEND_MULTIPLE -> streams(intent)
            else -> emptyList()
        }
        return text to uris
    }

    @Suppress("DEPRECATION")
    private fun stream(intent: Intent): Uri? =
        if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
        else intent.getParcelableExtra(Intent.EXTRA_STREAM)

    @Suppress("DEPRECATION")
    private fun streams(intent: Intent): List<Uri> =
        (if (Build.VERSION.SDK_INT >= 33) intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
        else intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)) ?: emptyList()

    /** Copies a shared file into the cache. */
    fun copy(ctx: Context, uri: Uri, into: File, index: Int): Item {
        val resolver = ctx.contentResolver
        var name = ""
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
            if (c.moveToFirst()) c.getColumnIndex(OpenableColumns.DISPLAY_NAME).takeIf { it >= 0 }?.let { name = c.getString(it) ?: "" }
        }
        val mime = resolver.getType(uri) ?: "application/octet-stream"
        val file = File(into, "$index")
        (resolver.openInputStream(uri) ?: error("cannot open $uri")).use { input -> file.outputStream().use { input.copyTo(it) } }
        return Item(file.path, ShareNames.safe(name, index), mime, file.length())
    }
}

/** Names of shared files (no Android API, so it is tested on the JVM). */
object ShareNames {
    /** The name to send: the shared one without folders, or `file-<n>` when there is none. */
    fun safe(name: String, index: Int): String {
        val base = name.substringAfterLast('/').substringAfterLast('\\').trim()
        return base.takeIf { it.isNotEmpty() && it != "." && it != ".." } ?: "file-${index + 1}"
    }
}

/** Receives another app's share, keeps it for the clips screen and opens pinohub there. */
class ShareActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Hub.init(this)
        val (text, uris) = ShareRequest.read(intent ?: Intent())
        val ctx = applicationContext
        // Copying can take a while (a video): off the UI thread, the activity stays (translucent) until it is done
        thread(name = "pinohub-share") {
            try {
                ShareRequest.clear(ctx)
                val dir = ShareRequest.dir(ctx).apply { mkdirs() }
                val files = uris.mapIndexedNotNull { i, uri ->
                    runCatching { ShareRequest.copy(this, uri, dir, i) }
                        .onFailure { AppLog.w("Share", "cannot copy a shared file: ${it.javaClass.simpleName}") }
                        .getOrNull()
                }
                if (text != null || files.isNotEmpty()) ShareRequest.store(ctx, ShareRequest.Pending(text, files))
            } finally {
                runOnUiThread {
                    Hub.launchIntent()?.let { startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)) }
                    finish()
                }
            }
        }
    }
}
