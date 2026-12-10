package dev.pinohub.hub

import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import java.io.File
import java.io.OutputStream

/**
 * Files pinohub hands to the user (the report, AdGuard's fixed settings) go to Download/pinohub,
 * where file managers and other apps' pickers find them. Writing again replaces the file.
 */
object Downloads {
    const val DIR = "pinohub"

    class Saved(val uri: Uri, val path: String)

    fun save(ctx: Context, name: String, mime: String, write: (OutputStream) -> Unit): Saved {
        val path = "${Environment.DIRECTORY_DOWNLOADS}/$DIR/$name"
        if (Build.VERSION.SDK_INT < 29) {
            // Before scoped storage there is no MediaStore.Downloads: the app's own folder.
            val file = File(ctx.getExternalFilesDir(null), name)
            file.outputStream().use(write)
            return Saved(Uri.fromFile(file), file.path)
        }
        val resolver = ctx.contentResolver
        val collection = MediaStore.Downloads.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY)
        val relative = "${Environment.DIRECTORY_DOWNLOADS}/$DIR/"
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
        (resolver.openOutputStream(uri, "wt") ?: error("cannot write $path")).use(write)
        return Saved(uri, path)
    }

    /** Opens Download/pinohub in the system file manager; falls back to the file itself. */
    fun openFolder(ctx: Context, file: Uri, mime: String): Boolean {
        val folder = DocumentsContract.buildDocumentUri(
            "com.android.externalstorage.documents",
            "primary:${Environment.DIRECTORY_DOWNLOADS}/$DIR",
        )
        val tries = listOf(
            Intent(Intent.ACTION_VIEW).setDataAndType(folder, DocumentsContract.Document.MIME_TYPE_DIR),
            Intent(Intent.ACTION_VIEW).setDataAndType(file, mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
        )
        for (intent in tries) {
            val ok = runCatching { ctx.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isSuccess
            if (ok) return true
        }
        return false
    }
}
