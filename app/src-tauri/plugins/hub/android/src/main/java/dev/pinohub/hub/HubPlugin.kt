package dev.pinohub.hub

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.core.app.ActivityCompat
import androidx.activity.result.ActivityResult
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSArray
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import dev.pinohub.hub.installer.Catalog
import dev.pinohub.hub.installer.Installer
import dev.pinohub.hub.installer.ShizukuShell
import dev.pinohub.hub.link.Link
import dev.pinohub.hub.link.SetupRequest
import dev.pinohub.hub.push.Clips
import dev.pinohub.hub.push.ShareRequest
import dev.pinohub.hub.push.PushClient
import dev.pinohub.hub.push.PushProtocol
import okhttp3.RequestBody.Companion.toRequestBody
import dev.pinohub.hub.tunnel.AdGuardBackup
import dev.pinohub.hub.tunnel.Automation
import dev.pinohub.hub.tunnel.Checks
import dev.pinohub.hub.link.ServerFinder
import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.Diagnostics
import dev.pinohub.hub.tunnel.Report
import dev.pinohub.hub.tunnel.ReportProgress
import dev.pinohub.hub.tunnel.TunnelOptions
import dev.pinohub.hub.tunnel.TunnelService
import dev.pinohub.hub.tunnel.TunnelSettings
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.Executors
import org.json.JSONObject

// Command arguments. Tauri builds them from JSON.
@InvokeArg
class SettingsArgs {
    var authKey: String = ""
    var hostname: String = ""
    var controlUrl: String = ""
    var useAdguard: Boolean = true
    var proxyPort: Int = 1081
    var exitEnabled: Boolean = true
    var exitHost: String = "127.0.0.1"
    var exitPort: Int = 1080
    var exitUser: String = ""
    var exitPassword: String = ""
    var powerMode: String = "auto"
    var excludedDomains: String = ""
    var adguardPassword: String = ""
    var adguardVpnPassword: String = ""
    var startOnBoot: Boolean = false
    var serverUrl: String = ""
}

@InvokeArg
class ActionArgs {
    lateinit var action: String
}

@InvokeArg
class AppArgs {
    lateinit var id: String
}

@InvokeArg
class FlagArgs {
    var value: Boolean = false
}

@InvokeArg
class PortArgs {
    var port: Int = 0
}

@InvokeArg
class StartArgs {
    var allowVpn: Boolean = true
}

@InvokeArg
class ClipListArgs {
    var before: String? = null
}

@InvokeArg
class ClipTextArgs {
    var text: String = ""
    var to: Array<String> = emptyArray()
}

@InvokeArg
class ClipToArgs {
    var to: Array<String> = emptyArray()
}

@InvokeArg
class ClipIdArgs {
    lateinit var id: String
}

@InvokeArg
class CatalogArgs {
    /** Also look up the latest releases (network). */
    var checkLatest: Boolean = false
}

/**
 * The entry from the WebView (Svelte) to the resident service. The command names and
 * permissions match build.rs and permissions/default.toml.
 */
@TauriPlugin
class HubPlugin(private val activity: Activity) : Plugin(activity) {

    init {
        Hub.init(activity)
    }

    private val settings get() = TunnelSettings(activity)

    /** Blocking work (status, probes, report) never runs on the UI thread. */
    private val worker = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-hub").apply { isDaemon = true } }

    private fun background(invoke: Invoke, block: () -> JSObject) {
        worker.execute {
            try {
                invoke.resolve(block())
            } catch (t: Throwable) {
                AppLog.e(TAG, "command failed", t)
                invoke.reject(t.message ?: t.javaClass.simpleName)
            }
        }
    }

    @Command
    fun status(invoke: Invoke) {
        background(invoke) {
            val s = settings
            val o = s.options
            val state = TunnelService.state
            // What the core runs with (or would start with): the companion apps it uses.
            val used = TunnelService.runningOptions ?: s.effectiveOptions
            val out = JSObject()
            out.put("routing", JSObject().put("adguard", used.useAdguard).put("adguardVpn", used.exitEnabled))
            out.put("vpnActive", TunnelService.runningVpn)
            out.put("state", state.name.lowercase())
            out.put("lastError", TunnelService.lastError)
            out.put("coreVersion", TunnelService.coreVersion())
            out.put("version", Hub.versionName())
            out.put("proxyPort", o.proxyPort)
            out.put("notifications", notificationsAllowed())
            out.put("batteryUnrestricted", batteryUnrestricted())
            out.put("hostname", o.hostname)
            out.put("onboarded", s.onboarded)
            out.put(
                "server",
                JSObject()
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
                out.put("checks", JSArray())
                out.put("settling", false)
            }
            out
        }
    }

    @Command
    fun getSettings(invoke: Invoke) {
        val s = settings
        val o = s.options
        val out = JSObject()
        out.put("authKey", o.authKey)
        out.put("hostname", o.hostname)
        out.put("controlUrl", o.controlUrl)
        out.put("useAdguard", o.useAdguard)
        out.put("proxyPort", o.proxyPort)
        out.put("exitEnabled", o.exitEnabled)
        out.put("exitHost", o.exitHost)
        out.put("exitPort", o.exitPort)
        out.put("exitUser", o.exitUser)
        out.put("exitPassword", o.exitPassword)
        out.put("powerMode", o.powerMode)
        out.put("excludedDomains", o.excludedDomains)
        out.put("adguardPassword", s.adguardPassword)
        out.put("adguardVpnPassword", s.adguardVpnPassword)
        out.put("startOnBoot", s.startOnBoot)
        out.put("serverUrl", s.serverUrl)
        invoke.resolve(out)
    }

    /** Saves the settings; a running service restarts when the tunnel options changed. Resolves `{ restarted }`. */
    @Command
    fun setSettings(invoke: Invoke) {
        val a = invoke.parseArgs(SettingsArgs::class.java)
        if (a.proxyPort !in 1024..65535 || a.exitPort !in 1..65535) {
            invoke.reject("ポートは 1024〜65535（AdGuard VPN は 1〜65535）で指定してください")
            return
        }
        if (a.proxyPort == a.exitPort && a.exitHost.trim() == "127.0.0.1") {
            invoke.reject("プロキシと AdGuard VPN に、同じポートは使えません")
            return
        }
        val serverUrl = PushProtocol.normalizeServer(a.serverUrl)
        if (serverUrl == null) {
            invoke.reject("サーバーのアドレスは http://ホスト名:ポート の形で指定してください")
            return
        }
        val s = settings
        val before = s.options
        val serverChanged = serverUrl != s.serverUrl
        if (serverChanged) {
            s.serverUrl = serverUrl
            // Another server numbers its messages anew
            s.lastSeq = 0
            PushClient.stop()
            Link.announce(activity)
        }
        s.options = TunnelOptions(
            authKey = a.authKey,
            hostname = a.hostname,
            controlUrl = a.controlUrl,
            useAdguard = a.useAdguard,
            proxyPort = a.proxyPort,
            exitEnabled = a.exitEnabled,
            exitHost = a.exitHost,
            exitPort = a.exitPort,
            exitUser = a.exitUser,
            exitPassword = a.exitPassword,
            powerMode = a.powerMode,
            excludedDomains = a.excludedDomains,
        )
        s.adguardPassword = a.adguardPassword
        s.adguardVpnPassword = a.adguardVpnPassword
        s.startOnBoot = a.startOnBoot
        Checks.forgetExit()
        val restart = TunnelService.state != CoreState.Stopped && s.options != before
        if (!restart) {
            if (serverChanged && TunnelService.state == CoreState.Running) {
                PushClient.start(activity, s.options.proxyPort)
            }
            return invoke.resolve(JSObject().put("restarted", false))
        }
        val allowVpn = TunnelService.runningAllowVpn
        withVpnConsent(invoke, allowVpn) {
            TunnelService.restart(activity, allowVpn)
            invoke.resolve(JSObject().put("restarted", true))
        }
    }

    // ---- VPN consent (only without AdGuard, where pinohub is the VPN) ----

    @Volatile
    private var afterConsent: (() -> Unit)? = null

    /** Runs [then] once Android allows pinohub's VPN (asks the user the first time). */
    private fun withVpnConsent(invoke: Invoke, allowVpn: Boolean = true, then: () -> Unit) {
        val ask = TunnelService.vpnConsent(activity, settings.effectiveOptions, allowVpn)
        if (ask == null) return then()
        afterConsent = then
        startActivityForResult(invoke, ask, "onVpnConsent")
    }

    @ActivityCallback
    private fun onVpnConsent(invoke: Invoke, result: ActivityResult) {
        val then = afterConsent
        afterConsent = null
        if (result.resultCode == Activity.RESULT_OK && then != null) {
            then()
            return
        }
        // Android closes the consent dialog at once while another app is the always-on VPN
        // (and pinohub then is not listed in the VPN settings either). Say so.
        worker.execute {
            val always = runCatching { Checks.alwaysOnVpn(activity) }.getOrNull()?.takeIf { it != activity.packageName }
            invoke.reject(
                if (always != null) "VPN の常時接続が ${Checks.appLabel(activity, always)} になっているため、起動できません"
                else "VPN の許可が必要です",
            )
        }
    }

    @Command
    fun start(invoke: Invoke) {
        val allowVpn = runCatching { invoke.parseArgs(StartArgs::class.java).allowVpn }.getOrDefault(true)
        withVpnConsent(invoke, allowVpn) {
            TunnelService.start(activity, allowVpn)
            invoke.resolve()
        }
    }

    @Command
    fun stop(invoke: Invoke) {
        runCatching { TunnelService.stop(activity) }
            .onSuccess { invoke.resolve() }
            .onFailure { invoke.reject(it.message ?: "stop failed") }
    }

    @Command
    fun restart(invoke: Invoke) {
        withVpnConsent(invoke) {
            TunnelService.restart(activity)
            invoke.resolve()
        }
    }

    /** Asks the server for a test message to this user's devices (it comes back as a notification). */
    @Command
    fun serverTest(invoke: Invoke) {
        background(invoke) {
            val (client, server) = PushClient.http() ?: error("サーバーに接続していません")
            val request = okhttp3.Request.Builder()
                .url(PushProtocol.apiUrl(server, "test"))
                .post(ByteArray(0).toRequestBody())
                .build()
            client.newCall(request).execute().use { res ->
                if (!res.isSuccessful) error("サーバーがエラーを返しました（HTTP ${res.code}）")
            }
            JSObject()
        }
    }

    // ---- Clips (the shared clipboard and files; docs/push.md) ----

    /** The history, newest first. `before`: older than this clip. */
    @Command
    fun clipsList(invoke: Invoke) {
        val args = invoke.parseArgs(ClipListArgs::class.java)
        background(invoke) { JSObject().put("clips", Clips.list(activity, args.before)).put("login", PushClient.login) }
    }

    /** The other users of the server (who a clip can go to). */
    @Command
    fun clipsUsers(invoke: Invoke) {
        background(invoke) { JSObject().put("users", Clips.users(activity)) }
    }

    @Command
    fun clipSendText(invoke: Invoke) {
        val args = invoke.parseArgs(ClipTextArgs::class.java)
        background(invoke) {
            if (args.text.isEmpty()) error("送るテキストがありません")
            JSObject().put("clip", Clips.sendText(activity, args.text, args.to.toList()))
        }
    }

    /** Lets the user pick a file and sends it. Resolves `{ cancelled }` or `{ clip }`. */
    @Command
    fun clipSendFile(invoke: Invoke) {
        val args = invoke.parseArgs(ClipToArgs::class.java)
        pendingClipTo = args.to.toList()
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*")
        startActivityForResult(invoke, intent, "onClipFilePicked")
    }

    private var pendingClipTo: List<String> = emptyList()

    @ActivityCallback
    private fun onClipFilePicked(invoke: Invoke, result: ActivityResult) {
        val uri = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || uri == null) {
            invoke.resolve(JSObject().put("cancelled", true))
            return
        }
        val to = pendingClipTo
        background(invoke) { JSObject().put("cancelled", false).put("clip", Clips.sendFile(activity, uri, to)) }
    }

    /** What another app shared to pinohub, waiting to be sent (it stays until sent or discarded). */
    @Command
    fun pendingShare(invoke: Invoke) {
        val p = ShareRequest.peek(activity)
        if (p == null) {
            invoke.resolve(JSObject().put("share", JSONObject.NULL))
            return
        }
        val files = JSArray()
        for (f in p.files) files.put(JSObject().put("name", f.name).put("mime", f.mime).put("size", f.size))
        invoke.resolve(JSObject().put("share", JSObject().put("text", p.text ?: JSONObject.NULL).put("files", files)))
    }

    /** Sends what was shared to [ClipToArgs.to] (and my own devices). Resolves `{ clips }`. */
    @Command
    fun sendShared(invoke: Invoke) {
        val args = invoke.parseArgs(ClipToArgs::class.java)
        background(invoke) {
            val p = ShareRequest.peek(activity) ?: error("送るものがありません")
            JSObject().put("clips", Clips.sendShared(activity, p, args.to.toList()))
        }
    }

    @Command
    fun discardShared(invoke: Invoke) {
        ShareRequest.clear(activity)
        invoke.resolve()
    }

    /** Puts a text clip on the clipboard. */
    @Command
    fun clipCopy(invoke: Invoke) {
        val args = invoke.parseArgs(ClipIdArgs::class.java)
        background(invoke) {
            Clips.copy(activity, Clips.get(activity, args.id))
            JSObject()
        }
    }

    /** Saves a clip to Download/pinohub. Resolves `{ path }`. */
    @Command
    fun clipSave(invoke: Invoke) {
        val args = invoke.parseArgs(ClipIdArgs::class.java)
        background(invoke) { JSObject().put("path", Clips.save(activity, Clips.get(activity, args.id))) }
    }

    /** Deletes a clip from everyone's history (only its sender may). */
    @Command
    fun clipDelete(invoke: Invoke) {
        val args = invoke.parseArgs(ClipIdArgs::class.java)
        background(invoke) {
            Clips.delete(activity, args.id)
            JSObject()
        }
    }

    /**
     * Looks for 3Pino Works Servers among the online devices of the tailnet (port 8100 only).
     * Only when the user asks; needs the core running and the tailnet logged in.
     */
    @Command
    fun findServer(invoke: Invoke) {
        // The port is a setting of the server; 0: not given
        val typedPort = invoke.parseArgs(PortArgs::class.java).port.takeIf { it > 0 }
        background(invoke) {
            val s = settings
            if (TunnelService.state != CoreState.Running) error("先に pinohub を起動してください")
            val ts = Diagnostics.tailscale()
            if (!ts.running) error("先に tailnet にログインしてください")
            val devices = ts.peers.filter { it.online }.map { ServerFinder.Device(it.name, it.ip, it.dns) }
            val found = ServerFinder.find(devices, (TunnelService.runningOptions ?: s.options).proxyPort, typedPort, s.serverUrl)
            val list = JSArray()
            found.forEach {
                list.put(JSObject().put("name", it.name).put("url", it.url).put("kind", it.kind.name.lowercase()).put("version", it.version))
            }
            JSObject().put("checked", devices.size).put("found", list)
        }
    }

    /** The address an app handed over with `pinohub://setup` (once), or null. The screen asks the user before using it. */
    @Command
    fun pendingSetup(invoke: Invoke) {
        val server = SetupRequest.take(activity)
        invoke.resolve(JSObject().put("server", server ?: JSONObject.NULL))
    }

    /** Offer pre-releases of the 3pino Works apps (the apps screen). */
    @Command
    fun setBeta(invoke: Invoke) {
        settings.beta = invoke.parseArgs(FlagArgs::class.java).value
        invoke.resolve()
    }

    /** The first-run setup is done (or shown again: false). */
    @Command
    fun setOnboarded(invoke: Invoke) {
        settings.onboarded = invoke.parseArgs(FlagArgs::class.java).value
        invoke.resolve()
    }

    /** AdGuard VPN's SOCKS5 with the saved settings, checked now. Resolves a check item. */
    @Command
    fun probeExit(invoke: Invoke) {
        background(invoke) {
            val item = Checks.probeExit(settings.options)
            JSObject()
                .put("level", item.level.code)
                .put("what", item.what)
                .put("fix", item.fix)
                .put("action", item.action)
                .put("actionLabel", item.actionLabel)
        }
    }

    @Command
    fun testInternet(invoke: Invoke) {
        background(invoke) {
            val (via, direct) = Diagnostics.testInternet(settings.options)
            JSObject().put("viaProxy", via).put("direct", direct)
        }
    }

    /**
     * Builds the report, copies it to the clipboard and also writes it to Download/pinohub as
     * `report_<date>_<time>.txt`.
     */
    @Command
    fun copyReport(invoke: Invoke) {
        background(invoke) {
            val text = Report.build(activity, withInternetTest = true)
            val saved = runCatching {
                val name = "report_${SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())}.txt"
                Downloads.save(activity, name, "text/plain") { it.write(text.toByteArray()) }
            }.onFailure { AppLog.w(TAG, "report not saved", it) }.getOrNull()
            if (saved != null) lastSaved = saved to "text/plain"
            activity.runOnUiThread {
                val cm = activity.getSystemService(ClipboardManager::class.java)
                cm.setPrimaryClip(ClipData.newPlainText("pinohub report", text))
            }
            JSObject().put("path", saved?.path ?: JSONObject.NULL).put("length", text.length)
        }
    }

    /** How far the report is (the screen asks now and then while it is made). Answers at once, even while the report runs. */
    @Command
    fun reportProgress(invoke: Invoke) {
        val s = ReportProgress.state()
        invoke.resolve(
            JSObject().put("running", s.running).put("done", s.done).put("total", s.total)
                .put("percent", ReportProgress.percent(s)).put("label", s.label),
        )
    }

    /** The last file saved to Download/pinohub, and its type (for [openSaved]). */
    @Volatile
    private var lastSaved: Pair<Downloads.Saved, String>? = null

    /** Opens Download/pinohub in the file manager (or the last saved file). Resolves `{ opened }`. */
    @Command
    fun openSaved(invoke: Invoke) {
        val (saved, mime) = lastSaved ?: return invoke.resolve(JSObject().put("opened", false))
        invoke.resolve(JSObject().put("opened", Downloads.openFolder(activity, saved.uri, mime)))
    }

    // ---- AdGuard's settings export ----

    /** The export the user picked last (read again when the fixed copy is written). */
    @Volatile
    private var backupUri: Uri? = null

    /** Lets the user pick AdGuard's settings export and checks it. Resolves `{ cancelled }` or the result. */
    @Command
    fun adguardReadBackup(invoke: Invoke) {
        val intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
            .addCategory(Intent.CATEGORY_OPENABLE)
            .setType("*/*")
            .putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("application/zip", "application/x-zip-compressed", "application/octet-stream"))
        startActivityForResult(invoke, intent, "onBackupPicked")
    }

    @ActivityCallback
    private fun onBackupPicked(invoke: Invoke, result: ActivityResult) {
        val uri = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || uri == null) {
            invoke.resolve(JSObject().put("cancelled", true))
            return
        }
        background(invoke) {
            val json = AdGuardBackup.read(activity, uri)
            val s = settings
            val a = AdGuardBackup.analyze(json, activity.packageName, s.options.proxyPort)
            backupUri = uri
            // The export carries the Automation password: pinohub's buttons need it.
            val pinSet = a.pin != null && a.pin != s.adguardPassword
            if (pinSet) s.adguardPassword = a.pin!!
            JSObject()
                .put("cancelled", false)
                .put("items", checksJson(a.items))
                .put("needsFix", a.needsFix)
                .put("pinSet", pinSet)
        }
    }

    /** Writes the fixed copy of the picked export to Download/pinohub. Resolves `{ path }`. */
    @Command
    fun adguardSaveFixed(invoke: Invoke) {
        background(invoke) {
            val src = backupUri ?: error("AdGuard の設定ファイルを選んでください")
            val port = settings.options.proxyPort
            val fixed = AdGuardBackup.fix(AdGuardBackup.read(activity, src), activity.packageName, port)
            val saved = Downloads.save(activity, "adguard_settings_pinohub.zip", "application/zip") { out ->
                AdGuardBackup.write(activity, src, out, fixed)
            }
            lastSaved = saved to "application/zip"
            JSObject().put("path", saved.path)
        }
    }

    /**
     * The buttons of the setup check. Resolves `{ ok }`; `ok` is false when the app's Automation
     * password is not set yet (the screen then asks for it).
     */
    @Command
    fun runAction(invoke: Invoke) {
        val action = invoke.parseArgs(ActionArgs::class.java).action
        val s = settings
        val ok = when (action) {
            "adguard_start" -> Automation.adguard(activity, s, "start")
            "adguard_proxy" -> Automation.adguardUsePinohub(activity, s, quiet = false)
            "vpn_connect" -> Automation.adguardVpn(activity, s, "connect")
            "battery" -> {
                activity.startActivity(
                    Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS)
                        .setData(Uri.parse("package:${activity.packageName}")),
                )
                true
            }
            "adguard_download" -> openDownload("adguard")
            "adguard_vpn_download" -> openDownload("adguardVpn")
            "adguard_open" -> Companions.open(activity, Companions.ADGUARD) || openDownload("adguard")
            "adguard_vpn_open" -> Companions.open(activity, Companions.ADGUARD_VPN) || openDownload("adguardVpn")
            "shizuku_open" -> ShizukuShell.installedManager(activity)?.let { Companions.open(activity, it) } ?: false
            "vpn_settings" -> {
                activity.startActivity(Intent(Settings.ACTION_VPN_SETTINGS))
                true
            }
            else -> {
                invoke.reject("unknown action: $action")
                return
            }
        }
        invoke.resolve(JSObject().put("ok", ok))
    }

    private fun openDownload(id: String): Boolean {
        val app = Companions.byId(id) ?: return false
        Companions.openUrl(activity, app.downloadUrl)
        return true
    }

    /** AdGuard and AdGuard VPN: installed or not, and their versions. */
    @Command
    fun companionApps(invoke: Invoke) {
        val list = JSArray()
        for (app in Companions.APPS) {
            val version = Companions.versionName(activity, app.pkg)
            list.put(
                JSObject()
                    .put("id", app.id)
                    .put("name", app.name)
                    .put("pkg", app.pkg)
                    .put("installed", version != null)
                    .put("version", version ?: JSONObject.NULL)
                    .put("icon", Icons.pngBase64(activity, app.pkg) ?: JSONObject.NULL)
                    .put("downloadUrl", app.downloadUrl),
            )
        }
        invoke.resolve(JSObject().put("apps", list))
    }

    /**
     * Installs AdGuard / AdGuard VPN from its official APK through Shizuku. Resolves like
     * installApp: `{ ok: true, version }` or `{ ok: false, code, message }`.
     */
    @Command
    fun installCompanion(invoke: Invoke) {
        val app = Companions.byId(invoke.parseArgs(AppArgs::class.java).id)
        if (app == null) {
            invoke.reject("unknown app")
            return
        }
        background(invoke) {
            try {
                val version = Installer.installCompanion(activity, app)
                Checks.forgetExit()
                JSObject().put("ok", true).put("version", version)
            } catch (f: Installer.Failure) {
                AppLog.w(TAG, "install ${app.id} failed: ${f.code}: ${f.message}")
                JSObject().put("ok", false).put("code", f.code).put("message", f.message)
            }
        }
    }

    /** Opens AdGuard / AdGuard VPN (their settings live there). Resolves `{ opened }`. */
    @Command
    fun openApp(invoke: Invoke) {
        val app = Companions.byId(invoke.parseArgs(AppArgs::class.java).id)
        if (app == null) {
            invoke.reject("unknown app")
            return
        }
        invoke.resolve(JSObject().put("opened", Companions.open(activity, app.pkg)))
    }

    // --- installs and updates through Shizuku (installer/) ---------------------------------

    /** `{ state, manager }`: state is ShizukuShell.State's code; manager the installed Shizuku app, if any. */
    @Command
    fun shizukuStatus(invoke: Invoke) {
        invoke.resolve(shizukuJson(ShizukuShell.state(activity)))
    }

    /** Asks Shizuku for the permission (its dialog). Resolves like shizukuStatus once answered. */
    @Command
    fun shizukuRequest(invoke: Invoke) {
        ShizukuShell.requestPermission(activity) { invoke.resolve(shizukuJson(it)) }
    }

    private fun shizukuJson(state: ShizukuShell.State): JSObject =
        JSObject()
            .put("state", state.code)
            .put("manager", ShizukuShell.installedManager(activity) ?: JSONObject.NULL)
            .put("icon", ShizukuShell.installedManager(activity)?.let { Icons.pngBase64(activity, it) } ?: JSONObject.NULL)

    /** Opens an installed catalog app. Resolves `{ opened }`. */
    @Command
    fun openCatalogApp(invoke: Invoke) {
        val entry = Catalog.byId(invoke.parseArgs(AppArgs::class.java).id)
        if (entry == null) {
            invoke.reject("unknown app")
            return
        }
        invoke.resolve(JSObject().put("opened", Companions.open(activity, entry.pkg)))
    }

    /**
     * The catalog with what is installed; with `checkLatest`, also the latest release of each
     * (`latest` is null when it could not be read, `latestError` says why).
     */
    @Command
    fun catalog(invoke: Invoke) {
        val checkLatest = invoke.parseArgs(CatalogArgs::class.java).checkLatest
        background(invoke) {
            val list = JSArray()
            val beta = settings.beta
            val entries = Catalog.entries(beta)
            val latest = if (checkLatest) {
                entries.map { e -> worker.submit<Result<Installer.Latest?>> { runCatching { Installer.latest(e, beta) } } }
                    .map { it.get() }
            } else {
                null
            }
            entries.forEachIndexed { i, e ->
                val o = JSObject()
                    .put("id", e.id)
                    .put("name", e.name)
                    .put("pkg", e.pkg)
                    .put("description", e.description)
                    .put("releasesUrl", e.releasesUrl())
                    .put("installed", Companions.versionName(activity, e.pkg) ?: JSONObject.NULL)
                    .put("icon", Icons.pngBase64(activity, e.pkg) ?: JSONObject.NULL)
                val r = latest?.get(i)
                o.put("latest", r?.getOrNull()?.version ?: JSONObject.NULL)
                o.put("latestError", r?.exceptionOrNull()?.let { it.message ?: it.javaClass.simpleName } ?: JSONObject.NULL)
                list.put(o)
            }
            JSObject().put("apps", list).put("beta", beta)
        }
    }

    /**
     * Installs or updates a catalog app to its latest release through Shizuku. Resolves
     * `{ ok: true, version }` or `{ ok: false, code, message }` (codes: Installer.Failure).
     * Updating pinohub itself ends this process when Android replaces it.
     */
    @Command
    fun installApp(invoke: Invoke) {
        val entry = Catalog.byId(invoke.parseArgs(AppArgs::class.java).id)
        if (entry == null) {
            invoke.reject("unknown app")
            return
        }
        background(invoke) {
            try {
                val latest = Installer.install(activity, entry, settings.beta)
                JSObject().put("ok", true).put("version", latest.version)
            } catch (f: Installer.Failure) {
                AppLog.w(TAG, "install ${entry.id} failed: ${f.code}: ${f.message}")
                JSObject().put("ok", false).put("code", f.code).put("message", f.message)
            }
        }
    }

    @Command
    fun requestNotifications(invoke: Invoke) {
        if (Build.VERSION.SDK_INT >= 33) {
            ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST_NOTIFICATIONS)
        }
        invoke.resolve()
    }

    /**
     * The Android settings of the setup, granted through Shizuku (the shell may grant them): the
     * notifications and the exception from battery optimization; also turns on start-on-boot. Each that
     * fails is left to its own button. Resolves `{ notifications, battery }` (allowed after this).
     */
    @Command
    fun grantWithShizuku(invoke: Invoke) {
        background(invoke) {
            val pkg = activity.packageName
            if (ShizukuShell.state(activity) == ShizukuShell.State.READY) {
                if (!notificationsAllowed()) {
                    val r = runCatching { ShizukuShell.exec(listOf("pm", "grant", pkg, Manifest.permission.POST_NOTIFICATIONS), 15) }
                    AppLog.i(TAG, "grant notifications: ${r.getOrNull()?.exitCode ?: r.exceptionOrNull()?.message}")
                }
                if (!batteryUnrestricted()) {
                    val r = runCatching { ShizukuShell.exec(listOf("cmd", "deviceidle", "whitelist", "+$pkg"), 15) }
                    AppLog.i(TAG, "battery exception: ${r.getOrNull()?.exitCode ?: r.exceptionOrNull()?.message}")
                }
            }
            settings.startOnBoot = true
            JSObject().put("notifications", notificationsAllowed()).put("battery", batteryUnrestricted())
        }
    }

    private fun notificationsAllowed(): Boolean =
        Build.VERSION.SDK_INT < 33 ||
            activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    private fun batteryUnrestricted(): Boolean =
        activity.getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(activity.packageName) == true

    private fun tailscaleJson(t: Diagnostics.Tailscale): JSObject {
        val peers = JSArray()
        t.peers.forEach {
            peers.put(JSObject().put("name", it.name).put("online", it.online).put("path", it.path).put("ip", it.ip))
        }
        val health = JSArray()
        t.health.forEach { health.put(it) }
        val ips = JSArray()
        t.selfIps.forEach { ips.put(it) }
        return JSObject()
            .put("state", t.state)
            .put("stateText", t.stateText)
            .put("network", t.network)
            .put("selfName", t.selfName)
            .put("selfIps", ips)
            .put("authUrl", t.authUrl)
            .put("health", health)
            .put("peers", peers)
            .put("error", t.error)
    }

    private fun checksJson(items: List<Checks.Item>): JSArray {
        val out = JSArray()
        items.forEach {
            out.put(
                JSObject()
                    .put("level", it.level.code)
                    .put("what", it.what)
                    .put("fix", it.fix)
                    .put("action", it.action)
                    .put("actionLabel", it.actionLabel),
            )
        }
        return out
    }

    companion object {
        private const val TAG = "HubPlugin"
        private const val REQUEST_NOTIFICATIONS = 7201
    }
}
