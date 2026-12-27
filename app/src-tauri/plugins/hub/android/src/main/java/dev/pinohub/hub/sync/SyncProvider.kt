package dev.pinohub.hub.sync

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.os.Binder
import android.os.Bundle
import android.os.Process
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.core.Core
import org.json.JSONObject

/**
 * The core's way into the sync's process: what happened (`wake`), the screen's commands (`call`) and the diagnostic
 * report's lines (`diagnose`). Not exported, and refuses any caller but pinohub itself. The core asks with an unstable
 * reference ([Core.ask]), so that it lives on when the system ends this process.
 */
class SyncProvider : ContentProvider() {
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
            val answer = when (method) {
                "wake" -> {
                    SyncEngine.wakeNow(ctx, args.opt("folder") as? String)
                    JSONObject()
                }
                "call" -> JSONObject().put("value", SyncEngine.call(ctx, args.getString("method"), args.getJSONObject("args")))
                "diagnose" -> JSONObject().put("value", SyncEngine.diagnose().orEmpty())
                else -> throw IllegalArgumentException("unknown method: $method")
            }
            Core.put(ctx, out, answer.toString())
        } catch (t: Throwable) {
            if (t !is SyncCore.Refused) AppLog.e("Sync", "$method failed", t)
            out.putString(Core.KEY_ERROR, t.message ?: t.javaClass.simpleName)
        }
        return out
    }

    override fun query(uri: Uri, projection: Array<out String>?, selection: String?, selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = null
    override fun getType(uri: Uri): String? = null
    override fun insert(uri: Uri, values: ContentValues?): Uri? = null
    override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = 0
    override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?): Int = 0
}
