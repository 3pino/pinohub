package dev.pinohub.hub.link

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Bundle
import dev.pinohub.hub.Hub
import dev.pinohub.hub.push.PushProtocol

/**
 * `pinohub://setup?server=http://host:8100`: an app that kept a server address of its own (before
 * pinohub took that over) hands it to pinohub. Nothing is set from here: the address waits in
 * [pending] until the screen asks for it and the user confirms.
 */
object SetupRequest {
    private const val PREFS = "pinohub-link"
    private const val KEY = "pending_server"

    /** The address in a `pinohub://setup` link, normalized; null if the link is something else or the address is not one. */
    fun parse(scheme: String?, host: String?, server: String?): String? {
        if (scheme != "pinohub" || host != "setup") return null
        return PushProtocol.normalizeServer(server ?: return null)?.takeIf { it.isNotEmpty() }
    }

    fun store(ctx: Context, server: String) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString(KEY, server).apply()
    }

    /** The waiting address, once (it is forgotten when read). */
    fun take(ctx: Context): String? {
        val prefs = ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val server = prefs.getString(KEY, null) ?: return null
        prefs.edit().remove(KEY).apply()
        return server
    }
}

/** Receives `pinohub://setup`, keeps the address for the screen and opens pinohub. */
class SetupActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Hub.init(this)
        val data = intent?.data
        val server = SetupRequest.parse(data?.scheme, data?.host, data?.getQueryParameter("server"))
        if (server != null) SetupRequest.store(this, server)
        Hub.launchIntent()?.let { startActivity(it.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)) }
        finish()
    }
}
