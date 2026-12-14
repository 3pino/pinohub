package dev.pinohub.hub.core

import android.content.Context
import android.content.Intent
import android.net.Uri
import org.json.JSONObject
import java.io.File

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

    /** Runs [method] in the core; throws with the core's message when it failed. */
    fun call(ctx: Context, method: String, args: JSONObject = JSONObject()): JSONObject {
        val uri = Uri.parse("content://${authority(ctx)}")
        val answer = ctx.contentResolver.call(uri, method, args.toString(), null)
            ?: error("Pinohub の常駐部分が応答しません")
        answer.getString(KEY_ERROR)?.let { error(it) }
        answer.getString(KEY_JSON)?.let { return JSONObject(it) }
        val path = answer.getString(KEY_FILE) ?: error("Pinohub の常駐部分が応答しません")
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
