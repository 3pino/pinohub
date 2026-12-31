package dev.pinohub.hub.link

import android.content.ContentProvider
import android.content.ContentValues
import android.content.UriMatcher
import android.database.Cursor
import android.database.MatrixCursor
import android.net.Uri
import android.os.Bundle
import android.os.ParcelFileDescriptor
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.installer.AppUpdates
import dev.pinohub.hub.permissions.PermissionNotices
import dev.pinohub.hub.push.PushClient
import org.json.JSONObject
import java.io.FileNotFoundException

/**
 * `content://dev.pinohub.app.link/server`: the server's address, the login on it, the connection
 * state and the tailnet's, for the 3pino Works apps (development/link.md). Read only. Also takes an app's request to update
 * itself, an app's message for its part of the server, its word that its permissions changed, and its choice of theme
 * ([call]); [openFile] gives a theme's CSS. Anyone but an installed catalog app signed with the catalog's certificate
 * (or pinohub itself, for the address and the themes) gets a SecurityException.
 */
class LinkProvider : ContentProvider() {
    private val matcher = UriMatcher(UriMatcher.NO_MATCH).apply {
        addURI(Link.AUTHORITY, "server", SERVER)
        addURI(Link.AUTHORITY, "theme/*", THEME_CSS)
    }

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
        return MatrixCursor(Link.SERVER_COLUMNS, 1).apply { addRow(Link.answer(ctx).row()) }
    }

    /**
     * An app asks pinohub to update it (`update_ready`, `update` or `update_download` and `update_install` with the
     * tag, `update_status`). Only for the catalog's apps, each about itself. Null for a method this pinohub does not
     * know.
     */
    override fun call(method: String, arg: String?, extras: Bundle?): Bundle? {
        val ctx = context ?: return null
        val caller = callingPackage
        val entry = Link.trusted(ctx, caller)
        // The themes are also for pinohub's own screen, which asks like the other apps
        val themed = entry?.id ?: "pinohub".takeIf { caller == Link.OWN_PACKAGE }
        if (themed != null && method == "theme") return ThemeCalls.state(themed)
        if (themed != null && method == "theme_change") return ThemeCalls.change(ctx, themed, arg)
        if (entry == null) {
            AppLog.w("LinkProvider", "refused $method: $caller")
            throw SecurityException("not a 3pino Works app")
        }
        return when (method) {
            "update_ready" -> AppUpdates.ready(ctx)
            "update" -> AppUpdates.start(ctx, entry, arg)
            "update_download" -> AppUpdates.download(ctx, entry, arg)
            "update_install" -> AppUpdates.install(ctx, entry, arg)
            "update_status" -> AppUpdates.status(ctx, entry)
            "up" -> up(entry.id, arg)
            // The app's permissions or what it needs changed (development/permissions.md)
            "permissions" -> Bundle().also { PermissionNotices.check(ctx) }
            else -> null
        }
    }

    /** `up`: [arg] is a JSON object for the caller's part of the server, sent through pinohub's connection. */
    private fun up(app: String, arg: String?): Bundle {
        val why = when {
            arg == null || arg.length > MAX_UP_CHARS -> if (arg == null) "bad_json" else "too_large"
            else -> {
                val data = runCatching { JSONObject(arg) }.getOrNull()
                if (data == null) "bad_json" else PushClient.sendUp(app, data)
            }
        }
        return Bundle().apply {
            putInt("v", Link.VERSION)
            putBoolean("ok", why == null)
            putString("reason", why ?: "")
        }
    }

    /** `theme/<name>`: the CSS of a theme, read only. */
    override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
        val ctx = context ?: throw FileNotFoundException()
        val caller = callingPackage
        if (caller != Link.OWN_PACKAGE && Link.trusted(ctx, caller) == null) {
            AppLog.w("LinkProvider", "refused: $caller")
            throw SecurityException("not a 3pino Works app")
        }
        val name = uri.lastPathSegment
        if (mode != "r" || name == null || matcher.match(uri) != THEME_CSS) throw FileNotFoundException()
        return ThemeCalls.css(name)
    }

    override fun getType(uri: Uri): String? = "vnd.android.cursor.item/vnd.dev.pinohub.server"
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    private companion object {
        const val SERVER = 1
        const val THEME_CSS = 2
        /** Well under a binder transaction's 1 MB. */
        const val MAX_UP_CHARS = 256 * 1024
    }
}
