package dev.pinohub.hub.core

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.display.DisplayManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.view.Display
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Companions
import dev.pinohub.hub.DeviceName
import dev.pinohub.hub.Downloads
import dev.pinohub.hub.Hub
import dev.pinohub.hub.copy.CopyFeature
import dev.pinohub.hub.data.DataFolder
import dev.pinohub.hub.data.SharedCopy
import dev.pinohub.hub.diag.DiagReport
import dev.pinohub.hub.display.DisplayChoices
import dev.pinohub.hub.display.DisplayControl
import dev.pinohub.hub.display.DisplayRefresh
import dev.pinohub.hub.installer.Catalog
import dev.pinohub.hub.installer.CompanionUpdates
import dev.pinohub.hub.installer.InstallJobs
import dev.pinohub.hub.installer.Installer
import dev.pinohub.hub.installer.ScreenInstall
import dev.pinohub.hub.installer.SelfUpdate
import dev.pinohub.hub.link.Link
import dev.pinohub.hub.link.ServerFinder
import dev.pinohub.hub.link.SetupRequest
import dev.pinohub.hub.permissions.PermissionNeeds
import dev.pinohub.hub.permissions.PermissionNotices
import dev.pinohub.hub.push.Clips
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.push.PushProtocol
import dev.pinohub.hub.push.ShareRequest
import dev.pinohub.hub.sync.SyncCore
import dev.pinohub.hub.tunnel.AdGuardBackup
import dev.pinohub.hub.tunnel.Automation
import dev.pinohub.hub.tunnel.Checks
import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.Diagnostics
import dev.pinohub.hub.tunnel.TunnelOptions
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.shizuku.PermissionWatch
import dev.threepino.shizuku.SettingChecks
import dev.threepino.shizuku.ShizukuShell
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors

/**
 * What the screen asks the core (through [CoreProvider]), run in the core's process, where the
 * service, the server connection and the settings live. The answers are the JSON the screen's
 * commands resolve with (HubPlugin passes them on); the method names are the commands' in snake case.
 * Everything that needs an activity (a picker, a permission dialog, opening another app) stays in
 * HubPlugin.
 */
object CoreApi {
    private const val TAG = "CoreApi"

    /** A failure meant for the screen (a wrong input, not running): its message is shown, nothing is logged. */
    class Refusal(message: String) : Exception(message)

    private fun refuse(message: String): Nothing = throw Refusal(message)

    /** The latest-release lookups of the catalog run side by side. */
    private val lookups = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-lookup").apply { isDaemon = true } }

    /** The methods that save a setting: the unified folder's files (DataFolder) and the shared copy follow. */
    private val SAVES = setOf(
        "set_settings", "set_beta", "set_onboarded", "set_copy_button", "display_start", "adguard_read",
        "grant_with_shizuku",
    )

    fun call(ctx: Context, method: String, a: JSONObject): JSONObject {
        // What was edited in the files is taken up when the screen reads the settings
        if (method == "get_settings") DataFolder.sync(ctx)
        return try {
            answer(ctx, method, a)
        } finally {
            if (method in SAVES) {
                DataFolder.sync(ctx)
                SharedCopy.sync(ctx)
            }
            // What the features need, or what is given, may have changed
            if (method in SAVES || method == "settings_fix") PermissionNotices.check(ctx)
        }
    }

    private fun answer(ctx: Context, method: String, a: JSONObject): JSONObject = when (method) {
        "status" -> status(ctx)
        "get_settings" -> getSettings(ctx)
        "sync_settings" -> SharedCopy.forScreen(ctx)
        "set_settings" -> setSettings(ctx, a)
        "own_vpn" -> JSONObject().put("ownVpn", TunnelSettings(ctx).effectiveOptions.ownVpn)
        "always_on_vpn" -> alwaysOnVpn(ctx)
        "server_test" -> serverTest()
        "clips_list" -> JSONObject().put("clips", Clips.list(ctx, a.optStringOrNull("before"))).put("login", PushClient.login)
        "clips_users" -> JSONObject().put("users", Clips.users(ctx))
        "clip_send_text" -> {
            val text = a.optString("text")
            if (text.isEmpty()) refuse("送るテキストがありません")
            JSONObject().put("clip", Clips.sendText(ctx, text, a.strings("to")))
        }
        "clip_send_file" -> JSONObject().put("clip", Clips.sendFile(ctx, Uri.parse(a.getString("uri")), a.strings("to")))
        "pending_share" -> pendingShare(ctx)
        // The device as a PC's extra screen: it asks the PC over the line the PC offered (display/DisplayControl.kt)
        "display_status" -> displayStatus()
        "display_start" -> displayStart(ctx, a)
        "display_stop" -> JSONObject().also { DisplayControl.cancel() }
        "display_options" -> displayOptions(ctx)
        "display_dialog_requested" -> JSONObject().put("requested", DisplayControl.takeOpenRequest())
        "send_shared" -> {
            val p = ShareRequest.peek(ctx) ?: refuse("送るものがありません")
            JSONObject().put("clips", Clips.sendShared(ctx, p, a.strings("to")))
        }
        "discard_shared" -> JSONObject().also { ShareRequest.clear(ctx) }
        "clip_copy" -> JSONObject().also { Clips.copy(ctx, Clips.get(ctx, a.getString("id"))) }
        "clip_save" -> JSONObject().put("path", Clips.save(ctx, Clips.get(ctx, a.getString("id"))))
        "clip_delete" -> JSONObject().also { Clips.delete(ctx, a.getString("id")) }
        "find_server" -> findServer(ctx, a.optInt("port", 0).takeIf { it > 0 })
        "pending_setup" -> JSONObject().put("server", SetupRequest.take(ctx) ?: JSONObject.NULL)
        "set_beta" -> JSONObject().also { TunnelSettings(ctx).beta = a.optBoolean("value") }
        "copy_button" -> copyButtonJson(CopyFeature.status(ctx))
        "set_copy_button" -> {
            CopyFeature.set(ctx, a.optBoolean("value"))?.let { refuse(it) }
            copyButtonJson(CopyFeature.status(ctx))
        }
        "set_onboarded" -> JSONObject().also { TunnelSettings(ctx).onboarded = a.optBoolean("value") }
        "probe_exit" -> checkJson(Checks.probeExit(TunnelSettings(ctx).options))
        "test_internet" -> {
            val (via, direct) = Diagnostics.testInternet(TunnelSettings(ctx).options)
            DiagReport.keepExternalIp(ctx, via, direct)
            JSONObject().put("viaProxy", via).put("direct", direct)
        }
        "connection_test" -> DiagReport.runConnectionTest(ctx)
        // The diagnostic report's parts (diag/DiagReport.kt)
        "diag_route" -> {
            val (server, proxy, device) = DiagReport.route(ctx)
            JSONObject().put("serverUrl", server).put("proxyUrl", proxy ?: JSONObject.NULL).put("device", device)
        }
        "diag_context" -> JSONObject().put("text", DiagReport.context(ctx))
        "diag_section" -> JSONObject().put("text", DiagReport.section(ctx, a.getString("name")) ?: "")
        "diag_logs" -> JSONObject().put(
            "logs",
            JSONArray(DiagReport.logs(ctx).map { JSONObject().put("title", it.title).put("text", it.text) }),
        )
        "diag_crash" -> JSONObject().put("entries", JSONArray(DiagReport.crash(ctx)))
        "diag_clear" -> JSONObject().also { DiagReport.clear(ctx) }
        "adguard_read" -> adguardRead(ctx, Uri.parse(a.getString("uri")))
        "adguard_save_fixed" -> adguardSaveFixed(ctx, Uri.parse(a.getString("uri")))
        "automation" -> automation(ctx, a.getString("action"))
        "catalog" -> catalog(ctx, a.optBoolean("checkLatest"))
        "update_work" -> JSONObject().put("apps", ScreenInstall.json(ScreenInstall.work(ctx, a.strings("ids"))))
        "install_app" -> ScreenInstall.install(ctx, a)
        "discard_install" -> JSONObject().also { ScreenInstall.discard(a.getString("id")) }
        "take_install_results" -> JSONObject().put("results", SelfUpdate.takeResults(ctx.filesDir, Hub.versionName()))
        "prepare_own_update" -> JSONObject().also {
            ScreenInstall.prepareOwn(ctx, a.optString("confirmed").ifEmpty { null })
        }
        "install_status" -> installStatus()
        "install_companion" -> installCompanion(ctx, a.getString("id"))
        "shizuku_status" -> JSONObject().put("state", ShizukuShell.state(ctx).code)
        "shizuku_request" -> JSONObject().put("state", ShizukuShell.awaitPermission(ctx, SHIZUKU_WAIT_S).code)
        "grant_with_shizuku" -> grantWithShizuku(ctx)
        "settings_check" -> settingsJson(ctx, SettingChecks.check(ctx, items(a)))
        "settings_fix" -> SettingChecks.fix(ctx, items(a)).let { settingsJson(ctx, it.items, it.shizuku) }
        "permissions" -> permissions(ctx)
        // Pinohub Sync (sync/SyncCore.kt): `{ method, args }`, the answer under `value`
        "sync" -> try {
            JSONObject().put("value", SyncCore.call(ctx, a.getString("method"), a.getJSONObject("args")))
        } catch (e: SyncCore.Refused) {
            refuse(e.message.orEmpty())
        }
        // asked by the sync's process (sync/SyncEngine.kt)
        "sync_env" -> SyncCore.env(ctx)
        "sync_keep" -> JSONObject().also { SyncCore.keep(ctx, a.getBoolean("on")) }
        else -> throw IllegalArgumentException("unknown method: $method")
    }

    /**
     * The settings the features in use need, and those of them not in place: `{ needed, missing }`, each
     * `[{ id, name }]`. Asked when the screen comes to the front: the notices follow.
     */
    private fun permissions(ctx: Context): JSONObject {
        val needed = PermissionNeeds.items(ctx)
        val missing = PermissionWatch.missing(ctx, needed)
        PermissionNotices.check(ctx)
        return JSONObject()
            .put("needed", JSONArray(PermissionWatch.encode(needed)))
            .put("missing", JSONArray(PermissionWatch.encode(missing)))
    }

    private fun status(ctx: Context): JSONObject {
        val s = TunnelSettings(ctx)
        val o = s.options
        val state = TunnelService.state
        // What the core runs with (or would start with): the companion apps it uses.
        val used = TunnelService.runningOptions ?: s.effectiveOptions
        val out = JSONObject()
        out.put("routing", JSONObject().put("adguard", used.useAdguard).put("adguardVpn", used.exitEnabled))
        out.put("vpnActive", TunnelService.runningVpn)
        out.put("state", state.name.lowercase())
        out.put("lastError", TunnelService.lastError)
        out.put("coreVersion", TunnelService.coreVersion())
        out.put("version", Hub.versionName())
        out.put("sdk", Build.VERSION.SDK_INT)
        out.put("proxyPort", o.proxyPort)
        out.put("notifications", notificationsAllowed(ctx))
        out.put("batteryUnrestricted", batteryUnrestricted(ctx))
        out.put("hostname", o.hostname)
        out.put("onboarded", s.onboarded)
        out.put(
            "server",
            JSONObject()
                .put("url", s.serverUrl)
                .put("state", PushClient.state.name.lowercase())
                .put("login", PushClient.login)
                .put("error", PushClient.error),
        )
        if (state == CoreState.Running) {
            val d = Diagnostics.status(used)
            out.put("tailscale", tailscaleJson(d.tailscale))
            out.put("checks", checksJson(d.checks))
            out.put("settling", d.settling)
        } else {
            out.put("tailscale", JSONObject.NULL)
            out.put("checks", JSONArray())
            out.put("settling", false)
        }
        return out
    }

    private fun getSettings(ctx: Context): JSONObject {
        val s = TunnelSettings(ctx)
        val o = s.options
        return JSONObject()
            .put("authKey", o.authKey)
            .put("hostname", o.hostname)
            .put("controlUrl", o.controlUrl)
            .put("useAdguard", o.useAdguard)
            .put("proxyPort", o.proxyPort)
            .put("exitEnabled", o.exitEnabled)
            .put("exitHost", o.exitHost)
            .put("exitPort", o.exitPort)
            .put("exitUser", o.exitUser)
            .put("exitPassword", o.exitPassword)
            .put("powerMode", o.powerMode)
            .put("excludedDomains", o.excludedDomains)
            .put("adguardPassword", s.adguardPassword)
            .put("adguardVpnPassword", s.adguardVpnPassword)
            .put("startOnBoot", s.startOnBoot)
            .put("displayOrientation", s.displayOrientation)
            .put("serverUrl", s.serverUrl)
    }

    /**
     * Saves the settings. Answers `{ restart, allowVpn, ownVpn }`: whether the running service must
     * restart with them (the screen asks for the VPN consent first when [TunnelOptions.ownVpn], then
     * sends the restart), and how it was running.
     */
    private fun setSettings(ctx: Context, a: JSONObject): JSONObject {
        val proxyPort = a.optInt("proxyPort", 1081)
        val exitPort = a.optInt("exitPort", 1080)
        val exitHost = a.optString("exitHost", "127.0.0.1")
        if (proxyPort !in 1024..65535 || exitPort !in 1..65535) {
            refuse("ポートは 1024〜65535（AdGuard VPN は 1〜65535）で指定してください")
        }
        if (proxyPort == exitPort && exitHost.trim() == "127.0.0.1") {
            refuse("プロキシと AdGuard VPN に、同じポートは使えません")
        }
        val serverUrl = PushProtocol.normalizeServer(a.optString("serverUrl"))
            ?: refuse("サーバーのアドレスは http://ホスト名:ポート の形で指定してください")
        val s = TunnelSettings(ctx)
        val before = s.options
        val serverChanged = serverUrl != s.serverUrl
        if (serverChanged) {
            s.serverUrl = serverUrl
            // Another server numbers its messages anew
            s.lastSeq = 0
            PushClient.stop()
            Link.announce(ctx)
        }
        s.options = TunnelOptions(
            authKey = a.optString("authKey"),
            hostname = a.optString("hostname"),
            controlUrl = a.optString("controlUrl"),
            useAdguard = a.optBoolean("useAdguard", true),
            proxyPort = proxyPort,
            exitEnabled = a.optBoolean("exitEnabled", true),
            exitHost = exitHost,
            exitPort = exitPort,
            exitUser = a.optString("exitUser"),
            exitPassword = a.optString("exitPassword"),
            powerMode = a.optString("powerMode", "auto"),
            excludedDomains = a.optString("excludedDomains"),
        )
        s.adguardPassword = a.optString("adguardPassword")
        s.adguardVpnPassword = a.optString("adguardVpnPassword")
        s.startOnBoot = a.optBoolean("startOnBoot")
        // Not part of the tunnel's options: the running service is not restarted for it
        if (a.has("displayOrientation")) s.displayOrientation = a.optString("displayOrientation")
        Checks.forgetExit()
        val restart = TunnelService.state != CoreState.Stopped && s.options != before
        if (!restart && serverChanged && TunnelService.state == CoreState.Running) {
            PushClient.start(ctx, s.options.proxyPort)
        }
        return JSONObject()
            .put("restart", restart)
            .put("allowVpn", TunnelService.runningAllowVpn)
            .put("ownVpn", s.effectiveOptions.ownVpn)
    }

    /** The app set as Android's always-on VPN when it is not pinohub: `{ label }` (null when none). */
    private fun alwaysOnVpn(ctx: Context): JSONObject {
        val always = runCatching { Checks.alwaysOnVpn(ctx) }.getOrNull()?.takeIf { it != ctx.packageName }
        return JSONObject().put("label", always?.let { Checks.appLabel(ctx, it) } ?: JSONObject.NULL)
    }

    /** Asks the server for a test message to this user's devices (it comes back as a notification). */
    private fun serverTest(): JSONObject {
        val (client, server) = PushClient.http() ?: refuse("サーバーに接続していません")
        val request = okhttp3.Request.Builder()
            .url(PushProtocol.apiUrl(server, "test"))
            .post(ByteArray(0).toRequestBody())
            .build()
        client.newCall(request).execute().use { res ->
            if (!res.isSuccessful) refuse("サーバーがエラーを返しました（HTTP ${res.code}）")
        }
        return JSONObject()
    }

    /** What the PC says of the use (the same words as its own `display_status`); `linked`: the line to the PC is there. */
    private fun displayStatus(): JSONObject {
        val s = DisplayControl.state()
        return JSONObject()
            .put("supported", true)
            .put("linked", s.connected)
            .put("state", s.state)
            .put("message", s.message)
            .put("progress", s.progress)
            .put("joined", JSONArray(DisplayControl.peerAddresses()))
    }

    /** What the dialog shows: the choices, and whether this screen shows 120 Hz. */
    private fun displayOptions(ctx: Context): JSONObject {
        val s = TunnelSettings(ctx)
        val screen = ctx.getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        val rates = screen?.supportedModes?.map { it.refreshRate }.orEmpty()
        val said = JSONObject().put("scale", s.displayScale)
            .put("fast", rates.isEmpty() || DisplayRefresh.shows(rates, DisplayChoices.FAST))
        val hz = s.displayHz
        if (hz > 0) said.put("hz", hz)
        return said
    }

    private fun displayStart(ctx: Context, a: JSONObject): JSONObject {
        val s = TunnelSettings(ctx)
        a.optJSONObject("options")?.let {
            s.displayScale = it.optInt("scale", s.displayScale)
            s.displayHz = it.optInt("hz", 0)
        }
        DisplayControl.start(DisplayChoices.scale(s.displayScale), s.displayHz)?.let { refuse(it) }
        return JSONObject()
    }

    private fun pendingShare(ctx: Context): JSONObject {
        val p = ShareRequest.peek(ctx) ?: return JSONObject().put("share", JSONObject.NULL)
        val files = JSONArray()
        for (f in p.files) files.put(JSONObject().put("name", f.name).put("mime", f.mime).put("size", f.size))
        return JSONObject().put("share", JSONObject().put("text", p.text ?: JSONObject.NULL).put("files", files))
    }

    private fun findServer(ctx: Context, typedPort: Int?): JSONObject {
        val s = TunnelSettings(ctx)
        if (TunnelService.state != CoreState.Running) refuse("先に Pinohub を起動してください")
        val ts = Diagnostics.tailscale()
        if (!ts.running) refuse("先に tailnet にログインしてください")
        val devices = ts.peers.filter { it.online }.map { ServerFinder.Device(DeviceName.short(it.dns) ?: it.name, it.ip, it.dns) }
        val found = ServerFinder.find(devices, (TunnelService.runningOptions ?: s.options).proxyPort, typedPort, s.serverUrl)
        val list = JSONArray()
        found.forEach {
            list.put(JSONObject().put("name", it.name).put("url", it.url).put("kind", it.kind.name.lowercase()).put("version", it.version))
        }
        return JSONObject().put("checked", devices.size).put("found", list)
    }

    /** Checks AdGuard's settings export the user picked; its Automation password is kept (the buttons need it). */
    private fun adguardRead(ctx: Context, uri: Uri): JSONObject {
        val json = AdGuardBackup.read(ctx, uri)
        val s = TunnelSettings(ctx)
        val a = AdGuardBackup.analyze(json, ctx.packageName, s.options.proxyPort)
        val pinSet = a.pin != null && a.pin != s.adguardPassword
        if (pinSet) s.adguardPassword = a.pin!!
        return JSONObject()
            .put("items", checksJson(a.items))
            .put("needsFix", a.needsFix)
            .put("pinSet", pinSet)
    }

    /** Writes the fixed copy of the export to Download/pinohub. Answers `{ path }`. */
    private fun adguardSaveFixed(ctx: Context, src: Uri): JSONObject {
        val port = TunnelSettings(ctx).options.proxyPort
        val fixed = AdGuardBackup.fix(AdGuardBackup.read(ctx, src), ctx.packageName, port)
        val saved = Downloads.save(ctx, Downloads.DIR, AdGuardBackup.FIXED_FILE, "application/zip") { out ->
            AdGuardBackup.write(ctx, src, out, fixed)
        }
        return JSONObject().put("path", saved.path)
    }

    /** The setup check's buttons that drive AdGuard / AdGuard VPN. `ok` is false without the app's Automation password. */
    private fun automation(ctx: Context, action: String): JSONObject {
        val s = TunnelSettings(ctx)
        val ok = when (action) {
            "adguard_start" -> Automation.adguard(ctx, s, "start")
            "adguard_proxy" -> Automation.adguardUsePinohub(ctx, s, quiet = false)
            "vpn_connect" -> Automation.adguardVpn(ctx, s, "connect")
            else -> throw IllegalArgumentException("unknown action: $action")
        }
        return JSONObject().put("ok", ok)
    }

    /**
     * The catalog and what is installed, and the installed companion apps; with [checkLatest] also each latest release.
     * Without icons (the screen draws them).
     */
    private fun catalog(ctx: Context, checkLatest: Boolean): JSONObject {
        val list = JSONArray()
        val beta = TunnelSettings(ctx).beta
        val entries = Catalog.entries(beta)
        val latest = if (checkLatest) {
            entries.map { e -> lookups.submit<Result<Installer.Latest?>> { runCatching { Installer.latest(e, beta) } } }
                .map { it.get() }
        } else {
            null
        }
        entries.forEachIndexed { i, e ->
            val o = JSONObject()
                .put("id", e.id)
                .put("name", e.name)
                .put("pkg", e.pkg)
                .put("description", e.description)
                .put("releasesUrl", e.releasesUrl())
                .put("installed", Companions.versionName(ctx, e.pkg) ?: JSONObject.NULL)
            val r = latest?.get(i)
            o.put("latest", r?.getOrNull()?.version ?: JSONObject.NULL)
            o.put("latestError", r?.exceptionOrNull()?.let { it.message ?: it.javaClass.simpleName } ?: JSONObject.NULL)
            list.put(o)
        }
        CompanionUpdates.rows(ctx, checkLatest, lookups).forEach { list.put(it) }
        return JSONObject().put("apps", list).put("beta", beta)
    }

    private fun installStatus(): JSONObject {
        val states = JSONObject()
        InstallJobs.snapshot().forEach { (id, phase) -> states.put(id, phase) }
        return JSONObject().put("states", states)
    }

    private fun installCompanion(ctx: Context, id: String): JSONObject {
        val app = Companions.byId(id) ?: throw IllegalArgumentException("unknown app")
        // Listed with the installs under way: pinohub's own update waits for it
        val job = "companion-${app.id}"
        if (!InstallJobs.begin(job)) {
            return JSONObject().put("ok", false).put("code", "busy").put("message", "このアプリのインストールを実行中です")
        }
        return try {
            val version = Installer.installCompanion(ctx, app)
            Checks.forgetExit()
            JSONObject().put("ok", true).put("version", version)
        } catch (f: Installer.Failure) {
            AppLog.w(TAG, "install ${app.id} failed: ${f.code}: ${f.message}")
            JSONObject().put("ok", false).put("code", f.code).put("message", f.message)
        } finally {
            InstallJobs.end(job)
        }
    }

    /**
     * The Android settings of the setup, granted through Shizuku (tauri-kit's SettingChecks): the
     * notifications and the exception from battery optimization; also turns on start-on-boot.
     * Answers `{ notifications, battery }`. Shizuku's binder comes to the core's process (its provider
     * lives here), so this runs here.
     */
    private fun grantWithShizuku(ctx: Context): JSONObject {
        if (ShizukuShell.state(ctx) == ShizukuShell.State.READY) {
            val r = SettingChecks.fix(ctx, listOf("notifications", "battery"))
            r.items.filter { !it.ok }.forEach { AppLog.i(TAG, "grant ${it.id}: ${it.error}") }
        }
        TunnelSettings(ctx).startOnBoot = true
        return JSONObject().put("notifications", notificationsAllowed(ctx)).put("battery", batteryUnrestricted(ctx))
    }

    private fun items(a: JSONObject): List<String> {
        val arr = a.getJSONArray("items")
        return (0 until arr.length()).map { arr.getString(it) }
    }

    private fun copyButtonJson(s: CopyFeature.Status): JSONObject = JSONObject()
        .put("on", s.on)
        .put("hasShizuku", s.hasShizuku)

    /** `{ state, items: [{ id, ok, error }] }` (the screen adds the installed Shizuku app). */
    private fun settingsJson(
        ctx: Context,
        items: List<SettingChecks.Outcome>,
        state: ShizukuShell.State = ShizukuShell.state(ctx),
    ): JSONObject {
        val list = JSONArray()
        items.forEach { list.put(JSONObject().put("id", it.id).put("ok", it.ok).put("error", it.error ?: JSONObject.NULL)) }
        return JSONObject().put("state", state.code).put("items", list)
    }

    private fun notificationsAllowed(ctx: Context): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            ctx.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun batteryUnrestricted(ctx: Context): Boolean =
        ctx.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(ctx.packageName) == true

    private fun tailscaleJson(t: Diagnostics.Tailscale): JSONObject {
        val peers = JSONArray()
        t.peers.forEach {
            peers.put(JSONObject().put("name", it.name).put("online", it.online).put("path", it.path).put("ip", it.ip).put("dns", it.dns).put("os", it.os))
        }
        return JSONObject()
            .put("state", t.state)
            .put("stateText", t.stateText)
            .put("network", t.network)
            .put("selfName", t.selfName)
            .put("selfIps", JSONArray(t.selfIps))
            .put("selfDns", t.selfDns)
            .put("authUrl", t.authUrl)
            .put("health", JSONArray(t.health))
            .put("peers", peers)
            .put("error", t.error)
    }

    private fun checkJson(item: Checks.Item): JSONObject =
        JSONObject()
            .put("level", item.level.code)
            .put("what", item.what)
            .put("fix", item.fix)
            .put("action", item.action)
            .put("actionLabel", item.actionLabel)

    private fun checksJson(items: List<Checks.Item>): JSONArray = JSONArray().also { out -> items.forEach { out.put(checkJson(it)) } }

    private fun JSONObject.optStringOrNull(key: String): String? = if (isNull(key)) null else optString(key)

    private fun JSONObject.strings(key: String): List<String> {
        val arr = optJSONArray(key) ?: return emptyList()
        return (0 until arr.length()).map { arr.getString(it) }
    }

    /** How long a Shizuku permission dialog may stay open. */
    private const val SHIZUKU_WAIT_S = 120L
}
