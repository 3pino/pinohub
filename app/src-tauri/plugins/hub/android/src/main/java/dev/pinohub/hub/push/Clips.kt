package dev.pinohub.hub.push

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import dev.pinohub.hub.Downloads
import dev.pinohub.hub.R
import dev.pinohub.hub.core.duringWork
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.updaterestart.WorkKind
import okhttp3.MediaType
import okhttp3.MediaType.Companion.toMediaTypeOrNull
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import okio.BufferedSink
import okio.source
import org.json.JSONArray
import org.json.JSONObject

/**
 * The shared clipboard and files of the server's users (development/push.md): the screen's history, sending,
 * and the notification's copy and save. Everything goes through the server (pino-works-server,
 * crates/pinohub), over the same proxy as the push connection. All calls block.
 */
object Clips {
    /** What came to the clipboard last (the user's copies are numbered by copy/CopyWatch too). */
    val copies = Copies()

    /** The files in the cache which are being read from the server (by clip). */
    private val reading = mutableListOf<String>()

    /** The history (sent and received), newest first. */
    fun list(ctx: Context, before: String?): JSONArray = JSONArray(getText(ctx, ClipRequests.listPath(before)))

    /** The other users of the server (who a clip can go to). */
    fun users(ctx: Context): JSONArray = JSONArray(getText(ctx, "users"))

    fun get(ctx: Context, id: String): Clip =
        Clip.of(JSONObject(getText(ctx, ClipRequests.clipPath(id)))) ?: error(ctx.getString(R.string.pinohub_clip_gone))

    fun sendText(ctx: Context, text: String, to: List<String>): JSONObject = duringWork(WorkKind.SEND) {
        val path = ClipRequests.createPath("text", to, "", "text/plain", TunnelSettings(ctx).deviceId)
        post(ctx, path, text.toByteArray(Charsets.UTF_8).toRequestBody("text/plain; charset=utf-8".toMediaTypeOrNull()))
    }

    /** Sends a file the user picked, streamed: there is no size limit. */
    fun sendFile(ctx: Context, uri: Uri, to: List<String>): JSONObject {
        val resolver = ctx.contentResolver
        val mime = resolver.getType(uri) ?: "application/octet-stream"
        var name = ""
        var size = -1L
        resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE), null, null, null)?.use { c ->
            if (c.moveToFirst()) {
                c.getColumnIndex(OpenableColumns.DISPLAY_NAME).takeIf { it >= 0 }?.let { name = c.getString(it) ?: "" }
                c.getColumnIndex(OpenableColumns.SIZE).takeIf { it >= 0 && !c.isNull(it) }?.let { size = c.getLong(it) }
            }
        }
        return duringWork(WorkKind.SEND) {
            sendStream(ctx, name.ifEmpty { "file" }, mime, size, to) { resolver.openInputStream(uri) ?: error("ファイルを開けません") }
        }
    }

    /** Sends what another app shared (ShareRequest), then forgets it. Returns the clips made. */
    fun sendShared(ctx: Context, pending: ShareRequest.Pending, to: List<String>): JSONArray = duringWork(WorkKind.SEND) {
        val made = JSONArray()
        pending.text?.let { made.put(sendText(ctx, it, to)) }
        for (f in pending.files) {
            val file = java.io.File(f.path)
            made.put(sendStream(ctx, f.name, f.mime, file.length(), to) { file.inputStream() })
        }
        ShareRequest.clear(ctx)
        made
    }

    private fun sendStream(ctx: Context, name: String, mime: String, size: Long, to: List<String>, open: () -> java.io.InputStream): JSONObject {
        val path = ClipRequests.createPath(ClipRequests.kindOf(mime), to, name, mime, TunnelSettings(ctx).deviceId)
        val body = object : RequestBody() {
            override fun contentType(): MediaType? = mime.toMediaTypeOrNull()
            override fun contentLength(): Long = size
            override fun writeTo(sink: BufferedSink) {
                open().source().use { sink.writeAll(it) }
            }
        }
        return post(ctx, path, body)
    }

    /** Deletes a clip from everyone's history (only its sender may). */
    fun delete(ctx: Context, id: String) {
        val (client, server) = http(ctx)
        val request = Request.Builder().url(PushProtocol.apiUrl(server, ClipRequests.clipPath(id))).delete().build()
        client.newCall(request).execute().use { res -> if (!res.isSuccessful) error(failure(res.code, res.body?.string())) }
    }

    /**
     * Puts a clip on this device's clipboard: a text as text; an image or a file as a content address of
     * a copy in the cache (the apps that paste get read access from Android; it serves as an image
     * and as a file). Writing needs no screen and no app in front.
     *
     * [number]: of a clip from another device ([Copies.next], taken when it came), which is not put there when
     * something was copied since. Without it, the user asked for this one.
     */
    fun copy(ctx: Context, clip: Clip, number: Long? = null) {
        val mine = number ?: copies.next()
        val manager = ctx.getSystemService(ClipboardManager::class.java)
        fun put(write: () -> Unit) {
            if (number == null) write() else copies.ifLatest(mine, write)
        }
        // Not a copy of the user's: auto-send skips it and never echoes it back
        if (clip.kind == "text") {
            val text = clip.text ?: text(ctx, clip.id)
            put {
                dev.pinohub.hub.copy.CopyWatch.ownText(text)
                manager.setPrimaryClip(ClipData.newPlainText("pinohub", text))
            }
            return
        }
        val (client, server) = http(ctx)
        val request = Request.Builder().url(PushProtocol.apiUrl(server, ClipRequests.clipPath(clip.id, data = true))).build()
        val root = java.io.File(ctx.cacheDir, CACHE_DIR)
        // A folder for each clip: its address is its own, and one being read does not touch another
        val file = java.io.File(java.io.File(root, clip.id), ClipRequests.fileNameOf(clip.name, clip.id, clip.mime))
        synchronized(reading) { reading.add(clip.id) }
        try {
            client.newCall(request).execute().use { res ->
                if (!res.isSuccessful) error(ctx.getString(R.string.pinohub_clip_gone))
                val body = res.body ?: error(ctx.getString(R.string.pinohub_clip_gone))
                file.parentFile?.mkdirs()
                file.outputStream().use { out -> body.byteStream().copyTo(out) }
            }
            val uri = androidx.core.content.FileProvider.getUriForFile(ctx, "${ctx.packageName}.fileprovider", file)
            put {
                dev.pinohub.hub.copy.CopyWatch.ownUri(uri.toString())
                manager.setPrimaryClip(ClipData.newUri(ctx.contentResolver, clip.name.ifEmpty { "pinohub" }, uri))
                // Only the copy which is on the clipboard stays (and those being read)
                synchronized(reading) {
                    root.listFiles()?.filter { it.name != clip.id && it.name !in reading }?.forEach { it.deleteRecursively() }
                }
            }
        } finally {
            synchronized(reading) { reading.remove(clip.id) }
        }
    }

    /** The content of a text clip which came without it (a large one). */
    fun text(ctx: Context, id: String): String = String(data(ctx, id), Charsets.UTF_8)

    private const val CACHE_DIR = "clip-copy"


    /** Saves a clip to Download/pinohub-clip. Returns where. */
    fun save(ctx: Context, clip: Clip): String {
        val (client, server) = http(ctx)
        val request = Request.Builder().url(PushProtocol.apiUrl(server, ClipRequests.clipPath(clip.id, data = true))).build()
        val name = clip.name.ifEmpty { if (clip.kind == "text") "${clip.id}.txt" else clip.id }
        val call = client.newCall(request)
        // An update of pinohub cancels it, and nothing of the file stays (Downloads.save)
        return duringWork(WorkKind.DOWNLOAD, { call.cancel() }) {
            call.execute().use { res ->
                if (!res.isSuccessful) error(ctx.getString(R.string.pinohub_clip_gone))
                val body = res.body ?: error(ctx.getString(R.string.pinohub_clip_gone))
                Downloads.save(ctx, Downloads.CLIP_DIR, name, clip.mime) { out -> body.byteStream().copyTo(out) }.path
            }
        }
    }

    private fun data(ctx: Context, id: String): ByteArray {
        val (client, server) = http(ctx)
        val request = Request.Builder().url(PushProtocol.apiUrl(server, ClipRequests.clipPath(id, data = true))).build()
        return client.newCall(request).execute().use { res ->
            if (!res.isSuccessful) error(ctx.getString(R.string.pinohub_clip_gone))
            res.body?.bytes() ?: error(ctx.getString(R.string.pinohub_clip_gone))
        }
    }

    private fun getText(ctx: Context, path: String): String {
        val (client, server) = http(ctx)
        val request = Request.Builder().url(PushProtocol.apiUrl(server, path)).build()
        return client.newCall(request).execute().use { res ->
            val text = res.body?.string() ?: ""
            if (!res.isSuccessful) error(failure(res.code, text))
            text
        }
    }

    private fun post(ctx: Context, path: String, body: RequestBody): JSONObject {
        val (client, server) = http(ctx)
        val request = Request.Builder().url(PushProtocol.apiUrl(server, path)).post(body).build()
        return client.newCall(request).execute().use { res ->
            val text = res.body?.string() ?: ""
            if (!res.isSuccessful) error(failure(res.code, text))
            JSONObject(text)
        }
    }

    private fun http(ctx: Context) = PushClient.http() ?: error(ctx.getString(R.string.pinohub_clip_offline))

    /** The server's message (`{"code":"...","message":"..."}`) when it gave one. */
    private fun failure(code: Int, body: String?): String {
        val message = body?.let { runCatching { JSONObject(it).optString("message") }.getOrNull() }?.takeIf { it.isNotEmpty() }
        return message ?: "サーバーがエラーを返しました（HTTP $code）"
    }
}
