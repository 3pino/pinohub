package dev.pinohub.hub.share

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.provider.Settings
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import dev.pinohub.hub.copy.CopyRules
import dev.pinohub.hub.permissions.PermissionNotices
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.tunnel.Diagnostics
import dev.pinohub.hub.tunnel.TunnelPaths
import dev.threepino.shizuku.SettingChecks
import dev.threepino.shizuku.ShizukuShell
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.Base64
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * This device as a target of mouse and keyboard sharing (development/share.md): answers the sources' requests,
 * keeps the core's rule to the approved nodes, and listens while something is approved. It runs in the process of
 * the resident service, between [start] and [stop]; everything is done on one thread.
 */
object ShareHub {
    private const val TAG = "Share"
    private const val CHANNEL = "pinohub-share-request"

    /** How often the approved nodes' addresses are read again; sooner while the core does not say them yet. */
    private const val FOLLOW_S = 30L
    private const val WAIT_S = 2L

    /** A request which is shown to the user. */
    private data class Asked(
        val cert: String,
        val add: String,
        val node: String,
        val name: String,
        var device: String,
    )

    private val work = Executors.newSingleThreadScheduledExecutor { Thread(it, "pinohub-share-hub") }
    private val asked = LinkedHashMap<String, Asked>()
    private var approvals: ShareApprovals? = null
    private var server: ShareServer? = null
    private var following: ScheduledFuture<*>? = null
    private var running = false

    private fun approvals(ctx: Context): ShareApprovals = approvals
        ?: ShareApprovals(ShareApprovals.file(ctx)).also { approvals = it }

    private fun rules(ctx: Context): File = TunnelPaths.of(ctx.filesDir).shareRules

    /** Before a core starts: its rule-set file must be there and whole. What the last run allowed stays. */
    fun prepare(file: File) {
        val whole = runCatching { JSONObject(file.readText()).getJSONArray("rules") }.isSuccess
        if (!whole) ShareRules.write(file, emptyList())
    }

    fun start(context: Context) {
        val ctx = context.applicationContext
        work.execute {
            running = true
            follow(ctx)
        }
    }

    fun stop() {
        work.execute {
            running = false
            following?.cancel(false)
            following = null
            server?.stop()
            server = null
        }
    }

    /** A `peer` message from the server. */
    fun signal(context: Context, from: String, data: JSONObject) {
        val ctx = context.applicationContext
        val signal = ShareSignal.read(data) ?: return
        work.execute { safely { handle(ctx, from, signal) } }
    }

    fun answer(context: Context, cert: String, allow: Boolean) {
        val ctx = context.applicationContext
        work.execute {
            safely {
                // Also of a request from before a restart, which is gone: the source asks again
                notifications(ctx).cancel(TAG, cert.hashCode())
                val request = asked.remove(cert) ?: return@safely
                val me = tailnet(ctx)?.me
                if (allow) {
                    approvals(ctx).approve(cert, request.add, request.node, request.name, request.device)
                    follow(ctx)
                    if (me != null) send(request.device, ShareSignal.Approved(me, own(), request.node))
                    askForRights(ctx)
                } else {
                    approvals(ctx).refuse(cert, request.add)
                    if (me != null) send(request.device, ShareSignal.Denied(me))
                }
            }
        }
    }

    fun revoke(context: Context, cert: String) {
        val ctx = context.applicationContext
        work.execute {
            safely {
                val gone = approvals(ctx).revoke(cert) ?: return@safely
                server?.closeUnapproved()
                follow(ctx)
                PermissionNotices.check(ctx)
                val me = tailnet(ctx)?.me ?: return@safely
                send(gone.device, ShareSignal.Removed(me))
            }
        }
    }

    /** For the screen: the approved sources, those which wait for an answer, and Shizuku. */
    fun status(context: Context): JSONObject {
        val ctx = context.applicationContext
        return work.submit<JSONObject> {
            fun row(cert: String, name: String) = JSONObject().put("cert", cert).put("name", name)
            JSONObject()
                .put("approved", JSONArray().also { list ->
                    approvals(ctx).all().forEach { list.put(row(it.cert, it.name)) }
                })
                .put("asked", JSONArray().also { list -> asked.values.forEach { list.put(row(it.cert, it.name)) } })
                .put("shizuku", ShizukuShell.state(ctx).code)
        }.get(5, TimeUnit.SECONDS)
    }

    /**
     * What being controlled needs, asked for right after 「許可」: Shizuku's permission, which shows Shizuku's
     * dialog when Pinohub has none yet, and to draw over other apps (the way back at a screen edge), which Shizuku
     * can allow. Without Shizuku now, the permission notices say what is missing. Off the hub's thread: the
     * dialog waits for the user.
     */
    private fun askForRights(ctx: Context) {
        thread(name = "pinohub-share-prepare") {
            safely {
                val ready = ShizukuShell.awaitPermission(ctx) == ShizukuShell.State.READY
                if (ready && !Settings.canDrawOverlays(ctx)) SettingChecks.fix(ctx, listOf(CopyRules.OVERLAY_ITEM))
                PermissionNotices.check(ctx)
            }
        }
    }

    private fun safely(work: () -> Unit) {
        runCatching(work).onFailure { AppLog.w(TAG, "failed: ${it.javaClass.simpleName}") }
    }

    private fun own(): String = Base64.getEncoder().encodeToString(ShareKey.certificate())

    private fun send(device: String, signal: ShareSignal) {
        PushClient.sendPeer(device, signal.data())
    }

    private fun tailnet(ctx: Context): ShareNodes.Tailnet? {
        val (me, others) = Diagnostics.nodes() ?: return null
        val state = runCatching { File(TunnelPaths.of(ctx.filesDir).tailscaleState, "tailscaled.state").readText() }
        return ShareNodes.tailnet(me, others, state.getOrNull() ?: return null)
    }

    private fun handle(ctx: Context, from: String, signal: ShareSignal) {
        if (!running) return
        when (signal) {
            is ShareSignal.Request -> request(ctx, from, signal)
            is ShareSignal.Removed -> {
                // From a source which was approved: a forged one only takes an approval away
                asked.values.filter { it.node == signal.node }.map { it.cert }.forEach {
                    asked.remove(it)
                    notifications(ctx).cancel(TAG, it.hashCode())
                }
                if (approvals(ctx).forget(signal.node)) {
                    server?.closeUnapproved()
                    follow(ctx)
                }
            }
            // A phone controls nothing
            else -> Unit
        }
    }

    private fun request(ctx: Context, from: String, request: ShareSignal.Request) {
        val net = tailnet(ctx) ?: return
        if (request.to != net.me) return
        // Only a node of the user's own; the name shown is the tailnet's, not what anyone sent
        val source = net.devices.firstOrNull { it.id == request.node } ?: return
        val approval = approvals(ctx).of(request.cert)
        if (approval != null) {
            approvals(ctx).approve(request.cert, request.add, request.node, approval.name, from)
            follow(ctx)
            send(from, ShareSignal.Approved(net.me, own(), request.node))
            return
        }
        if (approvals(ctx).isRefused(request.cert, request.add)) {
            send(from, ShareSignal.Denied(net.me))
            return
        }
        val shown = asked[request.cert]
        if (shown?.add == request.add) {
            shown.device = from
        } else {
            asked[request.cert] = Asked(request.cert, request.add, request.node, source.name, from)
            ask(ctx, request.cert, source.name)
        }
        send(from, ShareSignal.Pending(net.me))
    }

    /** Writes the rule for the approved nodes' present addresses, and listens while something is approved. */
    private fun follow(ctx: Context) {
        following?.cancel(false)
        following = null
        if (!running) return
        val allowed = approvals(ctx).nodes()
        // Without an approval the core is asked nothing: everyone is left out
        if (allowed.isEmpty()) {
            ShareRules.write(rules(ctx), emptyList())
            server?.stop()
            server = null
            return
        }
        val net = tailnet(ctx)
        // A node which stopped being the user's is left out
        if (net != null) {
            ShareRules.write(rules(ctx), net.devices.filter { it.id in allowed }.flatMap { it.ips })
        }
        val listening = server ?: ShareServer(ctx, approvals(ctx)).also { server = it }
        listening.start()
        val wait = if (net == null) WAIT_S else FOLLOW_S
        following = work.schedule({ safely { follow(ctx) } }, wait, TimeUnit.SECONDS)
    }

    private fun notifications(ctx: Context) = ctx.getSystemService(NotificationManager::class.java)

    private fun ask(ctx: Context, cert: String, name: String) {
        val manager = notifications(ctx)
        manager.createNotificationChannel(
            NotificationChannel(
                CHANNEL,
                ctx.getString(R.string.pinohub_channel_share_request),
                NotificationManager.IMPORTANCE_HIGH,
            ),
        )
        val text = ctx.getString(R.string.pinohub_share_request, name)
        val notification = Notification.Builder(ctx, CHANNEL)
            .setSmallIcon(R.drawable.pinohub_ic_stat)
            .setContentTitle(ctx.getString(R.string.pinohub_channel_share_request))
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .addAction(
                Notification.Action.Builder(null, ctx.getString(R.string.pinohub_share_allow), ShareReceiver.allow(ctx, cert))
                    .build(),
            )
            .addAction(
                Notification.Action.Builder(null, ctx.getString(R.string.pinohub_share_deny), ShareReceiver.deny(ctx, cert))
                    .build(),
            )
            .build()
        runCatching { manager.notify(TAG, cert.hashCode(), notification) }
    }
}
