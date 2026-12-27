package dev.pinohub.hub.core

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import org.json.JSONObject
import java.io.File
import java.util.UUID

/**
 * The screen's side of [CoreProvider]: asks the core's process and waits for its answer. Blocks
 * (a call may take as long as the work, an install or the report): never on the main thread.
 *
 * The screen must not touch the core's objects (TunnelService's state, PushClient, TunnelSettings,
 * the libbox classes) itself: in its process they are other copies, empty or out of date.
 */
object Core {
    const val KEY_JSON = "json"
    const val KEY_FILE = "file"
    const val KEY_ERROR = "error"
    const val RESULT_DIR = "core-results"

    /** The service, by name (the class itself would load the core's classes into the screen's process). */
    const val SERVICE = "dev.pinohub.hub.tunnel.TunnelService"
    const val ACTION_STOP = "dev.pinohub.hub.STOP"
    const val ACTION_RESTART = "dev.pinohub.hub.RESTART"
    const val EXTRA_ALLOW_VPN = "allow_vpn"

    fun authority(ctx: Context) = "${ctx.packageName}.core"

    /** The sync's process (sync/SyncProvider.kt). */
    fun syncAuthority(ctx: Context) = "${ctx.packageName}.sync"

    /** Characters (UTF-16) kept in a binder answer: well under its 1 MB. */
    private const val INLINE_CHARS = 100_000

    private const val NO_ANSWER = "Pinohub の常駐部分が応答しません"

    /** Runs [method] in the core; throws with the core's message when it failed. */
    fun call(ctx: Context, method: String, args: JSONObject = JSONObject()): JSONObject {
        val uri = Uri.parse("content://${authority(ctx)}")
        return read(ctx.contentResolver.call(uri, method, args.toString(), null))
    }

    /**
     * [call] between the core's process and the sync's, with an unstable reference to the provider: the system ends
     * the sync's process for a card which is taken out, and must not end the caller with it.
     */
    fun ask(ctx: Context, authority: String, method: String, args: JSONObject = JSONObject()): JSONObject {
        val client = ctx.contentResolver.acquireUnstableContentProviderClient(authority) ?: error(NO_ANSWER)
        try {
            return read(client.call(method, args.toString(), null))
        } finally {
            client.close()
        }
    }

    /** Puts a provider's answer into [out]; a large one goes through a file in the cache instead of the binder. */
    fun put(ctx: Context, out: Bundle, json: String) {
        if (json.length <= INLINE_CHARS) {
            out.putString(KEY_JSON, json)
            return
        }
        val dir = File(ctx.cacheDir, RESULT_DIR).apply { mkdirs() }
        val file = File(dir, "${UUID.randomUUID()}.json")
        file.writeText(json)
        out.putString(KEY_FILE, file.path)
    }

    private fun read(answer: Bundle?): JSONObject {
        if (answer == null) error(NO_ANSWER)
        answer.getString(KEY_ERROR)?.let { error(it) }
        answer.getString(KEY_JSON)?.let { return JSONObject(it) }
        val path = answer.getString(KEY_FILE) ?: error(NO_ANSWER)
        val file = File(path)
        try {
            return JSONObject(file.readText())
        } finally {
            file.delete()
        }
    }

    // The service's intents (TunnelService.start / restart / stop, without loading TunnelService here)

    fun startService(ctx: Context, allowVpn: Boolean = true) {
        ctx.startForegroundService(service(ctx).putExtra(EXTRA_ALLOW_VPN, allowVpn))
    }

    fun restartService(ctx: Context, allowVpn: Boolean = true) {
        ctx.startForegroundService(service(ctx).setAction(ACTION_RESTART).putExtra(EXTRA_ALLOW_VPN, allowVpn))
    }

    fun stopService(ctx: Context) {
        ctx.startService(service(ctx).setAction(ACTION_STOP))
    }

    private fun service(ctx: Context) = Intent().setClassName(ctx.packageName, SERVICE)
}
