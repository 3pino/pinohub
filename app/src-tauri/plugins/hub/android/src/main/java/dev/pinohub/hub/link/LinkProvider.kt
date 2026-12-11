package dev.pinohub.hub.link

import android.content.ContentProvider
import android.content.ContentValues
import android.content.UriMatcher
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub

/**
 * `content://dev.pinohub.app.link/server`: the server's address, the login on it and the connection
 * state, for the 3pino Works apps (docs/link.md). Read only. Anyone but an installed catalog app
 * signed with the catalog's certificate gets a SecurityException.
 */
class LinkProvider : ContentProvider() {
    private val matcher = UriMatcher(UriMatcher.NO_MATCH).apply { addURI(Link.AUTHORITY, "server", SERVER) }

    override fun onCreate(): Boolean {
        context?.let { Hub.init(it) }
        return true
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? {
        val ctx = context ?: return null
        if (matcher.match(uri) != SERVER) return null
        val caller = callingPackage
        if (caller != Link.OWN_PACKAGE && Link.trusted(ctx, caller) == null) {
            AppLog.w("LinkProvider", "refused: $caller")
            throw SecurityException("not a 3pino Works app")
        }
        return MatrixCursor(Link.SERVER_COLUMNS, 1).apply { addRow(Link.server(ctx).row()) }
    }

    override fun getType(uri: Uri): String? = "vnd.android.cursor.item/vnd.dev.pinohub.server"
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    private companion object {
        const val SERVER = 1
    }
}
