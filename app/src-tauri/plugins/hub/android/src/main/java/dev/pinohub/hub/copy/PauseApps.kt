package dev.pinohub.hub.copy

import android.content.Context
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.push.PushClient
import okhttp3.Request
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * The apps the copy button pauses for: Offsave's 「一時停止するアプリ」 (PayPay and the like, which do not run while an
 * accessibility service is on). One list for everyone on the server, read from Offsave's part of it
 * (`GET /offsave/api/shared-settings`, through the server connection's proxy) and kept for when the server is away.
 */
object PauseApps {
    private const val TAG = "PauseApps"

    /** Read again after this long, or when a message for Offsave came (its list may have changed). */
    const val MAX_AGE_MS = 15 * 60_000L

    private val worker = Executors.newSingleThreadExecutor { r -> Thread(r, "pinohub-pause-apps").apply { isDaemon = true } }
    private val reading = AtomicBoolean(false)

    fun packages(ctx: Context): Set<String> = CopySettings(ctx).pauseApps

    /** The next look reads the list again. */
    fun markStale(ctx: Context) {
        CopySettings(ctx).pauseAppsReadAt = 0
    }

    /** Reads the list in the background when it is old (does nothing without the server). */
    fun refreshIfStale(ctx: Context) {
        val s = CopySettings(ctx)
        val age = System.currentTimeMillis() - s.pauseAppsReadAt
        if (age in 0 until MAX_AGE_MS) return
        if (!reading.compareAndSet(false, true)) return
        val app = ctx.applicationContext
        worker.execute {
            try {
                read(app)
            } catch (t: Throwable) {
                AppLog.w(TAG, "not read: ${t.message ?: t.javaClass.simpleName}")
            } finally {
                reading.set(false)
            }
        }
    }

    private fun read(ctx: Context) {
        val (client, server) = PushClient.http() ?: return
        val request = Request.Builder().url("$server/offsave/api/shared-settings").build()
        client.newCall(request).execute().use { res ->
            // A server without Offsave: nothing to pause for
            if (res.code == 404) {
                save(ctx, emptySet())
                return
            }
            if (!res.isSuccessful) error("HTTP ${res.code}")
            save(ctx, CopyRules.pausePackages(res.body?.string() ?: ""))
        }
    }

    private fun save(ctx: Context, list: Set<String>) {
        val s = CopySettings(ctx)
        if (list != s.pauseApps) AppLog.i(TAG, "apps to pause for: ${list.sorted().joinToString()}")
        s.pauseApps = list
        s.pauseAppsReadAt = System.currentTimeMillis()
    }
}
