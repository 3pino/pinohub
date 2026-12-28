package dev.pinohub.hub

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import java.io.File
import java.io.OutputStream

/**
 * Files pinohub hands to the user go to a folder of Download, where file managers and other apps'
 * pickers find them: saved clips to Download/pinohub-clip, AdGuard's fixed settings to
 * Download/pinohub. Writing again replaces the file; a write that fails or is cancelled leaves none.
 */
object Downloads {
    const val DIR = "pinohub"
    const val CLIP_DIR = "pinohub-clip"

    class Saved(val uri: Uri, val path: String)

    fun save(ctx: Context, dir: String, name: String, mime: String, write: (OutputStream) -> Unit): Saved {
        val path = "${Environment.DIRECTORY_DOWNLOADS}/$dir/$name"
        if (Build.VERSION.SDK_INT < 29) {
            // Before scoped storage there is no MediaStore.Downloads: the app's own folder.
            val file = File(ctx.getExternalFilesDir(null), name)
            try {
                file.outputStream().use(write)
            } catch (t: Throwable) {
                file.delete()
                throw t
            }
            return Saved(Uri.fromFile(file), file.path)
        }
        val resolver = ctx.contentResolver
        val collection = MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val relative = "${Environment.DIRECTORY_DOWNLOADS}/$dir/"
        // Our own earlier file (apps see their own entries without any permission).
        val existing = resolver.query(
            collection,
            arrayOf(MediaStore.MediaColumns._ID),
            "${MediaStore.MediaColumns.DISPLAY_NAME} = ? AND ${MediaStore.MediaColumns.RELATIVE_PATH} = ?",
            arrayOf(name, relative),
            null,
        )?.use { c -> if (c.moveToFirst()) Uri.withAppendedPath(collection, c.getLong(0).toString()) else null }
        val uri = existing ?: resolver.insert(
            collection,
            ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, name)
                put(MediaStore.MediaColumns.MIME_TYPE, mime)
                put(MediaStore.MediaColumns.RELATIVE_PATH, relative)
            },
        ) ?: error("cannot create $path")
        try {
            (resolver.openOutputStream(uri, "wt") ?: error("cannot write $path")).use(write)
        } catch (t: Throwable) {
            runCatching { resolver.delete(uri, null, null) }
            throw t
        }
        return Saved(uri, path)
    }
}
