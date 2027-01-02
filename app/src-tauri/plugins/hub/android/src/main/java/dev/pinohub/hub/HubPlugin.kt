package dev.pinohub.hub

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.net.VpnService
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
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
import dev.pinohub.hub.core.Core
import dev.pinohub.hub.diag.DiagBridge
import dev.pinohub.hub.installer.Catalog
import dev.pinohub.hub.sync.FolderPath
import dev.threepino.shizuku.PermissionWatch
import dev.threepino.shizuku.ShizukuShell
import java.io.File
import java.util.concurrent.Executors
import org.json.JSONArray
import org.json.JSONObject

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
    var displayOrientation: String = "device"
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
class ItemsArgs {
    var items: Array<String> = emptyArray()
}

@InvokeArg
class ShareAnswerArgs {
    lateinit var cert: String
    var allow: Boolean = false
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
class DisplayOptionsArgs {
    var scale: Int = 100

    /** 0: none chosen. */
    var hz: Int = 0
}

@InvokeArg
class DisplayStartArgs {
    var options: DisplayOptionsArgs? = null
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
    var checkLatest: Boolean = false
}

/**
 * The command names match build.rs and permissions/default.toml.
 *
 * This runs in the screen's process (`:ui`): the service, the server connection and the settings are the core's, asked
 * through [Core]. Only what needs the activity (pickers, consent and permission dialogs, opening apps) or only reads
 * the package manager is done here.
 */
@TauriPlugin
class HubPlugin(private val activity: Activity) : Plugin(activity) {

    init {
        Hub.init(activity)
        DiagBridge.register(activity)
    }

    @Volatile
    private var permissionRequested = false

    override fun onNewIntent(intent: Intent) {
        if (PermissionWatch.takeOpenRequest(intent)) permissionRequested = true
    }

    /** Calls into the core never run on the UI thread. */
    private val worker = Executors.newCachedThreadPool { r -> Thread(r, "pinohub-hub").apply { isDaemon = true } }

    private fun background(invoke: Invoke, block: () -> JSONObject) {
        worker.execute {
            try {
                invoke.resolve(js(block()))
            } catch (t: Throwable) {
                // The class only: a message can hold what the user sent. The core logs its own failures
                AppLog.w(TAG, "command failed: ${t.javaClass.simpleName}")
                invoke.reject(t.message ?: t.javaClass.simpleName)
            }
        }
    }

    private fun core(invoke: Invoke, method: String, args: JSONObject = JSONObject()) =
        background(invoke) { Core.call(activity, method, args) }

    private fun js(o: JSONObject): JSObject = o as? JSObject ?: JSObject(o.toString())

    @Command
    fun status(invoke: Invoke) = core(invoke, "status")

    @Command
    fun getSettings(invoke: Invoke) = core(invoke, "get_settings")

    /** Resolves `{ changed, unreadable }`. */
    @Command
    fun syncSettings(invoke: Invoke) = core(invoke, "sync_settings")

    /** A running service restarts when the tunnel options changed. Resolves `{ restarted }`. */
    @Command
    fun setSettings(invoke: Invoke) {
        val a = invoke.parseArgs(SettingsArgs::class.java)
        val args = JSONObject()
            .put("authKey", a.authKey)
            .put("hostname", a.hostname)
            .put("controlUrl", a.controlUrl)
            .put("useAdguard", a.useAdguard)
            .put("proxyPort", a.proxyPort)
            .put("exitEnabled", a.exitEnabled)
            .put("exitHost", a.exitHost)
            .put("exitPort", a.exitPort)
            .put("exitUser", a.exitUser)
            .put("exitPassword", a.exitPassword)
            .put("powerMode", a.powerMode)
            .put("excludedDomains", a.excludedDomains)
            .put("adguardPassword", a.adguardPassword)
            .put("adguardVpnPassword", a.adguardVpnPassword)
            .put("startOnBoot", a.startOnBoot)
            .put("displayOrientation", a.displayOrientation)
            .put("serverUrl", a.serverUrl)
        worker.execute {
            val r = try {
                Core.call(activity, "set_settings", args)
            } catch (t: Throwable) {
                invoke.reject(t.message ?: t.javaClass.simpleName)
                return@execute
            }
            if (!r.optBoolean("restart")) return@execute invoke.resolve(JSObject().put("restarted", false))
            val allowVpn = r.optBoolean("allowVpn", true)
            withVpnConsent(invoke, allowVpn, r.optBoolean("ownVpn")) {
                Core.restartService(activity, allowVpn)
                invoke.resolve(JSObject().put("restarted", true))
            }
        }
    }

    @Volatile
    private var afterConsent: (() -> Unit)? = null

    /** [ownVpn]: whether the core would be the VPN with the saved settings; null asks the core. Call off the UI thread. */
    private fun withVpnConsent(invoke: Invoke, allowVpn: Boolean = true, ownVpn: Boolean? = null, then: () -> Unit) {
        val needed = try {
            allowVpn && (ownVpn ?: Core.call(activity, "own_vpn").optBoolean("ownVpn"))
        } catch (t: Throwable) {
            invoke.reject(t.message ?: t.javaClass.simpleName)
            return
        }
        val ask = if (needed) VpnService.prepare(activity) else null
        if (ask == null) return then()
        afterConsent = then
        activity.runOnUiThread { startActivityForResult(invoke, ask, "onVpnConsent") }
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
            val label = runCatching { Core.call(activity, "always_on_vpn").optString("label").takeIf { it.isNotEmpty() && it != "null" } }.getOrNull()
            invoke.reject(
                if (label != null) "VPN の常時接続が $label になっているため、起動できません"
                else "VPN の許可が必要です",
            )
        }
    }

    @Command
    fun start(invoke: Invoke) {
        val allowVpn = runCatching { invoke.parseArgs(StartArgs::class.java).allowVpn }.getOrDefault(true)
        worker.execute {
            withVpnConsent(invoke, allowVpn) {
                Core.startService(activity, allowVpn)
                invoke.resolve()
            }
        }
    }

    @Command
    fun stop(invoke: Invoke) {
        runCatching { Core.stopService(activity) }
            .onSuccess { invoke.resolve() }
            .onFailure { invoke.reject(it.message ?: "stop failed") }
    }

    @Command
    fun restart(invoke: Invoke) {
        worker.execute {
            withVpnConsent(invoke) {
                Core.restartService(activity)
                invoke.resolve()
            }
        }
    }

    @Command
    fun serverTest(invoke: Invoke) = core(invoke, "server_test")

    /** Newest first. `before`: only older than this clip. */
    @Command
    fun clipsList(invoke: Invoke) {
        val args = invoke.parseArgs(ClipListArgs::class.java)
        core(invoke, "clips_list", JSONObject().put("before", args.before ?: JSONObject.NULL))
    }

    @Command
    fun clipsUsers(invoke: Invoke) = core(invoke, "clips_users")

    /** Mouse and keyboard sharing: who may control this device, and who asks. */
    @Command
    fun shareStatus(invoke: Invoke) = core(invoke, "share_status")

    @Command
    fun shareAnswer(invoke: Invoke) {
        val args = invoke.parseArgs(ShareAnswerArgs::class.java)
        core(invoke, "share_answer", JSONObject().put("cert", args.cert).put("allow", args.allow))
    }

    @Command
    fun shareRevoke(invoke: Invoke) {
        val args = invoke.parseArgs(ShareAnswerArgs::class.java)
        core(invoke, "share_revoke", JSONObject().put("cert", args.cert))
    }

    @Command
    fun clipSendText(invoke: Invoke) {
        val args = invoke.parseArgs(ClipTextArgs::class.java)
        core(invoke, "clip_send_text", JSONObject().put("text", args.text).put("to", JSONArray(args.to.toList())))
    }

    /** Resolves `{ cancelled }` or `{ clip }`. */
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
        // The picker's grant is pinohub's (the app, not this process): the core reads the file
        val args = JSONObject().put("uri", uri.toString()).put("to", JSONArray(pendingClipTo))
        background(invoke) { Core.call(activity, "clip_send_file", args).put("cancelled", false) }
    }

    /** What another app shared stays until sent or discarded. */
    @Command
    fun pendingShare(invoke: Invoke) = core(invoke, "pending_share")

    /** Also goes to my own devices. Resolves `{ clips }`. */
    @Command
    fun sendShared(invoke: Invoke) {
        val args = invoke.parseArgs(ClipToArgs::class.java)
        core(invoke, "send_shared", JSONObject().put("to", JSONArray(args.to.toList())))
    }

    @Command
    fun discardShared(invoke: Invoke) = core(invoke, "discard_shared")

    @Command
    fun clipCopy(invoke: Invoke) = core(invoke, "clip_copy", JSONObject().put("id", invoke.parseArgs(ClipIdArgs::class.java).id))

    /** Resolves `{ path }`. */
    @Command
    fun clipSave(invoke: Invoke) = core(invoke, "clip_save", JSONObject().put("id", invoke.parseArgs(ClipIdArgs::class.java).id))

    /** From everyone's history; only its sender may. */
    @Command
    fun clipDelete(invoke: Invoke) = core(invoke, "clip_delete", JSONObject().put("id", invoke.parseArgs(ClipIdArgs::class.java).id))

    /** Only when the user asks: it probes the tailnet's devices. */
    @Command
    fun findServer(invoke: Invoke) {
        // 0: not given
        core(invoke, "find_server", JSONObject().put("port", invoke.parseArgs(PortArgs::class.java).port))
    }

    /** The address an app handed over with `pinohub://setup` (once), or null. The screen asks the user before using it. */
    @Command
    fun pendingSetup(invoke: Invoke) = core(invoke, "pending_setup")

    @Command
    fun displayStatus(invoke: Invoke) = core(invoke, "display_status")

    @Command
    fun displayStart(invoke: Invoke) {
        val options = invoke.parseArgs(DisplayStartArgs::class.java).options
        val args = JSONObject()
        if (options != null) args.put("options", JSONObject().put("scale", options.scale).put("hz", options.hz))
        core(invoke, "display_start", args)
    }

    @Command
    fun displayStop(invoke: Invoke) = core(invoke, "display_stop")

    @Command
    fun displayOptions(invoke: Invoke) = core(invoke, "display_options")

    /** The tap on the extra screen's offer is told only once. */
    @Command
    fun displayDialogRequested(invoke: Invoke) = core(invoke, "display_dialog_requested")

    @Command
    fun permissions(invoke: Invoke) = core(invoke, "permissions")

    /** Resolves `{ requested }`, true only once for each permission notice. */
    @Command
    fun takePermissionRequest(invoke: Invoke) {
        val requested = PermissionWatch.takeOpenRequest(activity.intent) || permissionRequested
        permissionRequested = false
        invoke.resolve(JSObject().put("requested", requested))
    }

    @Command
    fun setBeta(invoke: Invoke) = core(invoke, "set_beta", JSONObject().put("value", invoke.parseArgs(FlagArgs::class.java).value))

    /** Resolves `{ on, hasShizuku }`. */
    @Command
    fun copyButton(invoke: Invoke) = core(invoke, "copy_button")

    /** Turning it on grants the missing permissions through Shizuku. */
    @Command
    fun setCopyButton(invoke: Invoke) =
        core(invoke, "set_copy_button", JSONObject().put("value", invoke.parseArgs(FlagArgs::class.java).value))

    @Command
    fun setOnboarded(invoke: Invoke) = core(invoke, "set_onboarded", JSONObject().put("value", invoke.parseArgs(FlagArgs::class.java).value))

    /** Resolves a check item. */
    @Command
    fun probeExit(invoke: Invoke) = core(invoke, "probe_exit")

    @Command
    fun testInternet(invoke: Invoke) = core(invoke, "test_internet")

    /** The result is kept for the diagnostic report. */
    @Command
    fun connectionTest(invoke: Invoke) = core(invoke, "connection_test")

    @Command
    fun diagRoute(invoke: Invoke) = core(invoke, "diag_route")

    @Command
    fun diagContext(invoke: Invoke) = core(invoke, "diag_context")

    @Command
    fun diagLogs(invoke: Invoke) = core(invoke, "diag_logs")

    @Command
    fun diagCrash(invoke: Invoke) = core(invoke, "diag_crash")

    @Command
    fun diagClear(invoke: Invoke) = core(invoke, "diag_clear")

    /** Read again when the fixed copy is written. */
    @Volatile
    private var backupUri: Uri? = null

    /** Resolves `{ cancelled }` or the result. */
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
            val r = Core.call(activity, "adguard_read", JSONObject().put("uri", uri.toString()))
            backupUri = uri
            r.put("cancelled", false)
        }
    }

    /** Resolves `{ path }`. */
    @Command
    fun adguardSaveFixed(invoke: Invoke) {
        background(invoke) {
            val src = backupUri ?: error("AdGuard の設定ファイルを選択してください")
            val r = Core.call(activity, "adguard_save_fixed", JSONObject().put("uri", src.toString()))
            JSONObject().put("path", r.getString("path"))
        }
    }

    /** Resolves `{ ok }`; `ok` is false when the app's Automation password is not set yet. */
    @Command
    fun runAction(invoke: Invoke) {
        val action = invoke.parseArgs(ActionArgs::class.java).action
        val ok = when (action) {
            "adguard_start", "adguard_proxy", "vpn_connect" ->
                return core(invoke, "automation", JSONObject().put("action", action))
            "battery" -> return background(invoke) {
                val r = Core.call(activity, "settings_fix", JSONObject().put("items", JSONArray(listOf("battery"))))
                JSONObject().put("ok", r.getJSONArray("items").getJSONObject(0).getBoolean("ok"))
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

    /** Resolves `{ ok: true, version }` or `{ ok: false, code, message }`. */
    @Command
    fun installCompanion(invoke: Invoke) {
        val id = invoke.parseArgs(AppArgs::class.java).id
        if (Companions.byId(id) == null) return invoke.reject("unknown app")
        core(invoke, "install_companion", JSONObject().put("id", id))
    }

    /** Resolves `{ opened }`. */
    @Command
    fun openApp(invoke: Invoke) {
        val app = Companions.byId(invoke.parseArgs(AppArgs::class.java).id)
        if (app == null) {
            invoke.reject("unknown app")
            return
        }
        invoke.resolve(JSObject().put("opened", Companions.open(activity, app.pkg)))
    }

    /** `{ state, manager }`: state is ShizukuShell.State's code; manager the installed Shizuku app, if any. */
    @Command
    fun shizukuStatus(invoke: Invoke) = background(invoke) { shizukuJson(Core.call(activity, "shizuku_status")) }

    /** Resolves like shizukuStatus once Shizuku's dialog is answered. */
    @Command
    fun shizukuRequest(invoke: Invoke) = background(invoke) { shizukuJson(Core.call(activity, "shizuku_request")) }

    /**
     * Checked in the core's process, where Shizuku's binder is. Resolves
     * `{ state, manager, items: [{ id, ok, error }] }` (app-kit-web's ChecksResult).
     */
    @Command
    fun settingsCheck(invoke: Invoke) {
        val items = JSONArray(invoke.parseArgs(ItemsArgs::class.java).items.toList())
        background(invoke) { shizukuJson(Core.call(activity, "settings_check", JSONObject().put("items", items))) }
    }

    @Command
    fun settingsFix(invoke: Invoke) {
        val items = JSONArray(invoke.parseArgs(ItemsArgs::class.java).items.toList())
        background(invoke) { shizukuJson(Core.call(activity, "settings_fix", JSONObject().put("items", items))) }
    }

    private fun shizukuJson(core: JSONObject): JSONObject {
        val manager = ShizukuShell.installedManager(activity)
        return core
            .put("manager", manager ?: JSONObject.NULL)
            .put("icon", manager?.let { Icons.pngBase64(activity, it) } ?: JSONObject.NULL)
    }

    /** Resolves `{ opened }`. */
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
     * `latest` is null when it could not be read (`latestError` says why). For the companion apps (`companion: true`) it
     * is set only when there is a newer version.
     */
    @Command
    fun catalog(invoke: Invoke) {
        val checkLatest = invoke.parseArgs(CatalogArgs::class.java).checkLatest
        background(invoke) {
            val r = Core.call(activity, "catalog", JSONObject().put("checkLatest", checkLatest))
            // The icons are drawn here: the screen's images stay out of the core's process
            val apps = r.getJSONArray("apps")
            for (i in 0 until apps.length()) {
                val o = apps.getJSONObject(i)
                o.put("icon", Icons.pngBase64(activity, o.getString("pkg")) ?: JSONObject.NULL)
            }
            r
        }
    }

    /** Resolves `{ apps: [{ id, name, work, mark }] }`. */
    @Command
    fun updateWork(invoke: Invoke) = core(invoke, "update_work", invoke.getArgs())

    /**
     * installer/ScreenInstall.kt says what it takes and resolves with. Updating pinohub itself ends this process when
     * Android replaces it.
     */
    @Command
    fun installApp(invoke: Invoke) {
        val args = invoke.getArgs()
        val id = args.optString("id")
        if (Catalog.byId(id) == null && Companions.updatable(id) == null) return invoke.reject("unknown app")
        core(invoke, "install_app", args)
    }

    @Command
    fun discardInstall(invoke: Invoke) = core(invoke, "discard_install", invoke.getArgs())

    /** How installs ended before pinohub replaced itself, told only once. Resolves `{ results }`. */
    @Command
    fun takeInstallResults(invoke: Invoke) = core(invoke, "take_install_results")

    /** Call after the screen has saved: pinohub's own update follows. */
    @Command
    fun prepareOwnUpdate(invoke: Invoke) = core(invoke, "prepare_own_update", invoke.getArgs())

    /** Phases: `downloading`, `waiting`, `installing`. */
    @Command
    fun installStatus(invoke: Invoke) = core(invoke, "install_status")

    @Command
    fun requestNotifications(invoke: Invoke) {
        if (Build.VERSION.SDK_INT >= 33) {
            ActivityCompat.requestPermissions(activity, arrayOf(Manifest.permission.POST_NOTIFICATIONS), REQUEST_NOTIFICATIONS)
        }
        invoke.resolve()
    }

    /**
     * Also turns on start-on-boot. A setting which cannot be granted is left to its own button. Resolves
     * `{ notifications, battery }`: what is allowed after this.
     */
    @Command
    fun grantWithShizuku(invoke: Invoke) = core(invoke, "grant_with_shizuku")

    // Answers of the core's "sync" method are not always objects: they come as `{ value }`.

    private fun syncAsk(method: String, args: JSONObject): JSONObject =
        Core.call(activity, "sync", JSONObject().put("method", method).put("args", args))

    /** `{ method, args }`: `method` is the command's name on a PC. */
    @Command
    fun syncCall(invoke: Invoke) {
        val args = invoke.getArgs()
        val call = JSONObject().put("method", args.getString("method")).put("args", args.optJSONObject("args") ?: JSONObject())
        core(invoke, "sync", call)
    }

    /** Resolves `{ value }`: the folder, or null when it was cancelled. */
    @Command
    fun syncPickFolder(invoke: Invoke) {
        startActivityForResult(invoke, Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), "onSyncFolderPicked")
    }

    @ActivityCallback
    private fun onSyncFolderPicked(invoke: Invoke, result: ActivityResult) {
        val tree = result.data?.data
        if (result.resultCode != Activity.RESULT_OK || tree == null) {
            invoke.resolve(JSObject().put("value", JSONObject.NULL))
            return
        }
        @Suppress("DEPRECATION")
        val folder = FolderPath.of(tree.authority, DocumentsContract.getTreeDocumentId(tree), Environment.getExternalStorageDirectory())
        if (folder == null) {
            invoke.reject("このフォルダは同期できません")
            return
        }
        background(invoke) { syncAsk("sync_picked", JSONObject().put("root", folder.path)) }
    }

    @Command
    fun syncOpen(invoke: Invoke) {
        val id = invoke.getArgs().getString("id")
        background(invoke) {
            val root = syncAsk("sync_root", JSONObject().put("id", id)).getString("value")
            @Suppress("DEPRECATION")
            val document = FolderPath.id(File(root), Environment.getExternalStorageDirectory())
            val opened = document != null && runCatching {
                val uri = DocumentsContract.buildDocumentUri(FolderPath.STORAGE, document)
                activity.startActivity(
                    Intent(Intent.ACTION_VIEW)
                        .setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
                )
            }.isSuccess
            if (!opened) error("フォルダを開けません")
            JSONObject().put("value", JSONObject.NULL)
        }
    }

    companion object {
        private const val TAG = "HubPlugin"
        private const val REQUEST_NOTIFICATIONS = 7201
    }
}
