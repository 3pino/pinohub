package dev.pinohub.hub.core

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.os.Binder
import android.os.Bundle
import android.os.Process
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import org.json.JSONObject

/**
 * The screen's way into the core: `call(method, args)` runs [CoreApi] in the core's process and
 * answers with JSON. Not exported, and refuses any caller but pinohub itself. Declared without a
 * process of its own, so it lives with the service; a call starts the core's process when it is not
 * running (without starting the service).
 *
 * A large answer (the diagnostic log's parts, a list of large text clips) goes through a file in the cache instead
 * of the binder, whose transactions are limited to 1 MB ([Core.put]).
 */
class CoreProvider : ContentProvider() {
    override fun onCreate(): Boolean {
        context?.let { Hub.init(it) }
        return true
    }

    override fun call(method: String, arg: String?, extras: Bundle?): Bundle {
        val ctx = context ?: error("no context")
        if (Binder.getCallingUid() != Process.myUid()) throw SecurityException("pinohub only")
        val out = Bundle()
        try {
            val args = if (arg.isNullOrEmpty()) JSONObject() else JSONObject(arg)
            Core.put(ctx, out, CoreApi.call(ctx, method, args).toString())
        } catch (t: Throwable) {
            // The message only where it cannot hold what the user sent or a setting's value
            if (t !is CoreApi.Refusal) AppLog.e(TAG, "$method failed", t, withMessage = method in MESSAGE_LOGGED)
            out.putString(Core.KEY_ERROR, t.message ?: t.javaClass.simpleName)
        }
        return out
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = null
    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0

    private companion object {
        const val TAG = "CoreProvider"

        /** Methods whose failures say nothing of the user's clips, files or settings. */
        val MESSAGE_LOGGED = setOf(
            "status", "server_test", "find_server", "catalog", "install_app", "install_companion", "test_internet",
            "connection_test", "shizuku_status", "shizuku_request", "grant_with_shizuku", "settings_check",
            "settings_fix", "update_work", "discard_install", "take_install_results", "prepare_own_update",
        )
    }
}
