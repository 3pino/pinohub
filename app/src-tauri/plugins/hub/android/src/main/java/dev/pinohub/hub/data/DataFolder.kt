package dev.pinohub.hub.data

import android.content.Context
import android.content.SharedPreferences
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.copy.CopySettings
import dev.pinohub.hub.display.DisplayChoices
import dev.pinohub.hub.display.DisplayOrientation
import dev.pinohub.hub.push.PushProtocol
import dev.pinohub.hub.tunnel.CoreLogs
import dev.pinohub.hub.tunnel.TunnelOptions
import dev.pinohub.hub.tunnel.TunnelPaths
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.sharedsettings.Spec
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.nio.file.attribute.PosixFilePermissions
import java.security.MessageDigest
import dev.threepino.sharedsettings.Item as SharedItem

/**
 * The files are the master copy of the settings. SharedPreferences keep a copy of each value, and the app reads that
 * copy: the service, the receivers, LinkProvider and the masking of the log read settings as soon as the process
 * starts. [sync] keeps the two the same: the files win, except for a value of the copy that changed since the last
 * sync (the screen saved it, or an older version ran in between) or whose value at that sync is not known. The copy
 * of the secrets is in a file of its own ([TunnelSettings.SECRET_PREFS]), which the backup leaves out.
 *
 * [start] moves the settings and the node's state here once; a later one removes the old `files/tunnel/`. Until
 * everything is placed (`local/migration-state.json`) the old folder stays in use.
 *
 * Only the core's process uses this: [dev.pinohub.hub.Hub.init] starts it before anything else of that process
 * runs, and the screen's process asks the core through CoreProvider.
 */
class DataFolder(
    private val filesDir: File,
    private val tunnel: SharedPreferences,
    private val copy: SharedPreferences,
    private val secretPrefs: SharedPreferences,
    private val info: (String) -> Unit,
    private val warn: (String) -> Unit,
) {
    private val root = root(filesDir)
    private val secrets = File(root, "secrets")
    private val local = File(root, "local")
    private val oldState = File(filesDir, "tunnel/tailscale")
    private val newState = File(secrets, TAILSCALE_STATE)

    /** Never while the core runs: only at the process's start. */
    fun start() = synchronized(LOCK) {
        runCatching { separateSecrets() }
            .onFailure { warn("the secrets stay with the settings (${it.javaClass.simpleName})") }
        // Before the move: what this start moves is removed by a later one
        val movedBefore = recorded()
        if (!moved(filesDir)) {
            try {
                move()
            } catch (t: Throwable) {
                // The class only: a message can quote a value. Tried again when the core's process starts next
                failure = t.javaClass.simpleName
                warn("the files stay in the old folder: the move failed ($failure)")
                return@synchronized
            }
            info("moved the settings and the node's state to $DIR")
        }
        failure = null
        val record = File(local, RECORD)
        if (record.exists() && runCatching { JSONObject(record.readText()) }.isFailure) {
            warn("$RECORD cannot be read; the unified folder stays in use")
        }
        val takenOver = File(local, RETIRED).exists() || runCatching { takeOverState() }
            .onFailure { warn("the old folder's node state is not taken over (${it.javaClass.simpleName})") }
            .isSuccess && signedIn(File(oldState, STATE_FILE)) != null
        sync()
        if (movedBefore && takenOver) {
            runCatching { removeOld() }
                .onFailure { warn("the old folder is not removed (${it.javaClass.simpleName})") }
        }
    }

    /** Does nothing before the move. */
    fun sync() {
        synchronized(LOCK) {
            if (!moved(filesDir)) return
            runCatching { merge() }.onFailure { warn("the settings are not synced (${it.javaClass.simpleName})") }
        }
    }

    /**
     * [sync], with [share] on the settings file in between ([SharedCopy]): what the app changed is in the file
     * before, and what [share] changed there reaches SharedPreferences after. Nothing else writes the file
     * meanwhile. Null before the move.
     */
    fun <T> syncWith(share: (File) -> T): T? {
        synchronized(LOCK) {
            if (!moved(filesDir)) return null
            sync()
            return share(file(Place.SETTINGS)).also { sync() }
        }
    }

    /**
     * The versions before kept the secrets with the settings, in a file the backup takes. They move to
     * [secretPrefs], also those that an older version run since wrote there again. An empty one does not replace a
     * stored one, as that version may only not have found it: after the move, the file's value is taken then.
     */
    private fun separateSecrets() {
        val stored = tunnel.all
        val keys = SECRET_KEYS.filter { it in stored }
        if (keys.isEmpty()) return
        val filesDecide = moved(filesDir)
        val into = secretPrefs.edit()
        for (key in keys) {
            val value = stored[key] as? String
            if (!value.isNullOrEmpty()) into.putString(key, value) else if (filesDecide) into.remove(key)
        }
        // Where they are stays until the new file is written: tried again at the next start
        if (!into.commit()) throw IOException("cannot write the secrets")
        tunnel.edit().apply { keys.forEach { remove(it) } }.commit()
    }

    private fun move() {
        makeDirs()
        var placedState = false
        try {
            // The node's state first: what follows only points at it
            if (oldState.exists()) {
                placeState()
                placedState = true
            }
            val values = ITEMS.associateWith { raw(it) }
            // As TunnelSettings reads it: without the flag, a device that joined the tailnet is set up. Unknown
            // otherwise: the key is left out, so that this stays so
            val joined = if (oldState.list().isNullOrEmpty()) null else true
            fun content(place: Place) = JSONObject().also { json ->
                if (place == Place.SETTINGS) json.put(SCHEMA, SCHEMA_VERSION)
                for (item in ITEMS) {
                    if (item.place != place) continue
                    val value = values[item] ?: if (item.key == ONBOARDED) joined else item.default
                    if (value != null) put(json, item, value)
                }
            }
            // The settings last, all keys at once
            for (place in listOf(Place.SECRETS, Place.DEVICE, Place.SETTINGS)) {
                writeMoved(file(place), bytes(content(place)), keepOld = place != Place.SECRETS)
            }
            val seen = JSONObject()
            for (item in ITEMS) seen.put(item.path, digest(values[item]))
            write(stateFile(), bytes(JSONObject().put(SEEN, seen).put(TAILNET, loginDigest(oldState) ?: "")))
            record()
        } catch (t: Throwable) {
            // Nothing may stay that a later run would take for the node's state (the old one stays in use)
            staging(newState).deleteRecursively()
            if (placedState) newState.deleteRecursively()
            throw t
        }
    }

    private fun writeMoved(file: File, body: ByteArray, keepOld: Boolean) {
        if (keepOld && file.exists() && !file.readBytes().contentEquals(body)) setAside(file, "before-migration")
        write(file, body)
    }

    private fun record() {
        val record = JSONObject().put(SCHEMA, SCHEMA_VERSION).put("migratedIds", JSONArray().put(SETTINGS_ID))
        write(File(local, RECORD), bytes(record))
    }

    /**
     * Copies the old folder's node state into a folder of its own, then renames it into place: there is never half a
     * state. Tailscale's logs are left out (they are made again).
     */
    private fun placeState() {
        val staging = staging(newState)
        staging.deleteRecursively()
        makeSecretDir(staging)
        for (from in oldState.walkTopDown().onFail { _, e -> throw e }) {
            if (from.isDirectory || (from.name.startsWith("tailscaled.log") && from.name.endsWith(".txt"))) continue
            write(File(staging, from.toRelativeString(oldState)), from.readBytes())
        }
        if (newState.exists()) setAside(newState, "before-migration")
        Files.move(staging.toPath(), newState.toPath(), StandardCopyOption.ATOMIC_MOVE)
    }

    private fun staging(dir: File) = File(dir.parentFile, "${dir.name}.moving")

    /**
     * An older version run after the move keeps the node's state in the old folder. It is taken over when it signed in
     * there: its login differs from the one seen last and was written after the state in use. So neither the state its
     * core only makes (`{}`) nor an older login (a takeover tried again later) replaces the one in use. Before the
     * core starts.
     */
    private fun takeOverState() {
        val now = loginDigest(oldState) ?: return
        val state = readState()
        val before = if (state.has(TAILNET)) state.optString(TAILNET) else null
        if (before == now) return
        // What was there before is not known: the state in use stays
        if (before != null && File(oldState, STATE_FILE).lastModified() > File(newState, STATE_FILE).lastModified()) {
            placeState()
            info("took over the node state of the old folder")
        }
        write(stateFile(), bytes(state.put(TAILNET, now)))
    }

    /**
     * Removes what the versions before left in `files/tunnel/`. From then on nothing is taken over from it: a version
     * before which runs again starts anew there.
     */
    private fun removeOld() {
        val paths = TunnelPaths.leftBehind(filesDir) ?: return
        val carried = readable(Place.SETTINGS) && readable(Place.SECRETS)
        val node = when (signedIn(File(oldState, STATE_FILE))) {
            false -> true
            true -> signedIn(File(newState, STATE_FILE)) == true
            null -> false
        }
        // Noted first: with a part gone, what is left must not be taken over
        val retired = File(local, RETIRED)
        if (!retired.exists()) write(retired, bytes(JSONObject().put(SCHEMA, SCHEMA_VERSION)))

        val old = OldFiles(paths.base.toPath())
        // The config libbox was given, with the auth key and the passwords
        old.file("configuration.json", carried)
        old.folder(paths.tailscaleState.name, node)
        val logs = listOf(paths.log, paths.prevLog, paths.running, paths.crashOutput) +
            (1..CoreLogs.KEEP).map { paths.lostLog(it) }
        logs.forEach { old.file(it.name) }
        // libbox's own, besides what the app names
        listOf("cache.db", "command.sock", "${paths.crashOutput.name}.old", "PlatformMetadata-pinohub.json")
            .forEach { old.file(it) }
        // The crash records hold copies of the config
        listOf(paths.crashReports.name, paths.temp.name, "oom_reports", "oom_draft", "power_reports", "power_draft")
            .forEach { old.folder(it) }
        // Files which were received are the user's
        old.emptyFolder("Taildrop")
        old.emptied()
        // Without a removal nothing is said: what is left stays at every start
        if (old.removed > 0 || old.failed.isNotEmpty()) {
            info("files/tunnel: ${old.removed} removed, ${old.left} left, failed: ${old.failed}")
        }
    }

    private fun readable(place: Place) = runCatching { JSONObject(file(place).readText()) }.isSuccess

    /** Whether a node's state file holds a sign-in. False without the file; null when it cannot be read. */
    private fun signedIn(file: File): Boolean? {
        if (!file.exists()) return false
        val json = runCatching { JSONObject(file.readText()) }.getOrNull() ?: return null
        return json.keys().asSequence().any { it.startsWith("profile-") }
    }

    /** Whether the record of the move is there and says so: for what cannot be undone, [moved] is too lenient. */
    private fun recorded(): Boolean = runCatching {
        val ids = JSONObject(File(local, RECORD).readText()).getJSONArray("migratedIds")
        (0 until ids.length()).any { ids.optString(it) == SETTINGS_ID }
    }.getOrDefault(false)

    /** Of the logins in the node's state (Tailscale saves a `profile-` entry only once signed in); null: none. */
    private fun loginDigest(dir: File): String? {
        val json = runCatching { JSONObject(File(dir, STATE_FILE).readText()) }.getOrNull() ?: return null
        val logins = json.keys().asSequence().filter { it.startsWith("profile-") }.sorted().toList()
        if (logins.isEmpty()) return null
        return sha256(logins.joinToString("\n") { "$it=${json.optString(it)}" }.toByteArray())
    }

    /** A value the file cannot have stays in the file, and the copy stays in use. */
    private fun merge() {
        makeDirs()
        // What apply() has not written yet goes to disk first: a later start must not read an older copy than the
        // one recorded below, and take it for a change
        for (each in listOf(tunnel, copy, secretPrefs)) each.edit().commit()
        val state = readState()
        val seen = state.optJSONObject(SEEN) ?: JSONObject()
        val files = Place.entries.associateWith { read(it) }
        val changed = mutableSetOf<Place>()
        val edits = mutableMapOf<SharedPreferences, SharedPreferences.Editor>()
        for (item in ITEMS) {
            val json = files[item.place] ?: continue
            val inCopy = raw(item)
            val inFile = fileValue(json, item)
            val base = seen.optString(item.path)
            // Not known (state.json lost): the copy, which is what the app uses
            val changedInCopy = inCopy != null && (base.isEmpty() || digest(inCopy) != base)
            if (inFile === Invalid && !changedInCopy) continue
            val value = when {
                changedInCopy || inFile == null -> inCopy
                else -> inFile
            }
            if (value != null) {
                if (value != inFile) {
                    put(json, item, value)
                    changed += item.place
                }
                if (value != inCopy) {
                    val editor = edits.getOrPut(prefs(item)) { prefs(item).edit() }
                    when (value) {
                        is String -> editor.putString(item.key, value)
                        is Boolean -> editor.putBoolean(item.key, value)
                        is Int -> editor.putInt(item.key, value)
                    }
                }
            }
            seen.put(item.path, digest(value))
        }
        edits.values.forEach { it.commit() }
        for (place in changed) {
            val json = files.getValue(place)!!
            if (place == Place.SETTINGS && !json.has(SCHEMA)) json.put(SCHEMA, SCHEMA_VERSION)
            write(file(place), bytes(json))
        }
        // Last: after an interrupted run the same values are merged again
        write(stateFile(), bytes(state.put(SEEN, seen)))
    }

    /**
     * Empty when there is no file; null when it cannot be read (it is left as it is). One that is not JSON is made again
     * from the copy: the settings and the device's file are kept aside, the secrets are not.
     */
    private fun read(place: Place): JSONObject? {
        val file = file(place)
        if (!file.exists()) return JSONObject()
        val text = try {
            file.readText()
        } catch (e: IOException) {
            warn("cannot read ${file.name} (${e.javaClass.simpleName})")
            return null
        }
        return try {
            JSONObject(text)
        } catch (_: JSONException) {
            // Not its message: it quotes the content
            warn("${file.name} is not JSON; it is made again")
            if (place == Place.SECRETS) Files.delete(file.toPath()) else setAside(file, "broken")
            JSONObject()
        }
    }

    private fun readState(): JSONObject =
        runCatching { JSONObject(stateFile().readText()) }.getOrDefault(JSONObject())

    private fun file(place: Place): File = when (place) {
        Place.SETTINGS -> File(root, "settings.jsonc")
        Place.SECRETS -> File(secrets, "tunnel-auth.json")
        Place.DEVICE -> File(local, "device.json")
    }

    private fun stateFile() = File(local, "state.json")

    private fun makeDirs() {
        makeDir(root)
        makeSecretDir(secrets)
        makeDir(local)
    }

    private fun makeDir(dir: File) {
        if (!dir.isDirectory && !dir.mkdirs() && !dir.isDirectory) throw IOException("cannot make ${dir.name}")
    }

    private fun makeSecretDir(dir: File) {
        makeDir(dir)
        onlyOwner(dir, "rwx------")
    }

    /** Atomically, readable by the app only. */
    private fun write(file: File, body: ByteArray) {
        val dir = file.parentFile ?: throw IOException("no folder for ${file.name}")
        makeDir(dir)
        val temp = File(dir, ".${file.name}.tmp")
        FileOutputStream(temp).use {
            onlyOwner(temp, "rw-------")
            it.write(body)
            it.fd.sync()
        }
        Files.move(temp.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE)
    }

    private fun onlyOwner(file: File, mode: String) {
        runCatching { Files.setPosixFilePermissions(file.toPath(), PosixFilePermissions.fromString(mode)) }
    }

    private fun setAside(file: File, why: String) {
        val aside = File(file.parentFile, "${file.name}.$why-${System.currentTimeMillis()}")
        Files.move(file.toPath(), aside.toPath())
        warn("${file.name} is kept as ${aside.name}")
    }

    private fun prefs(item: Item): SharedPreferences = when {
        item.place == Place.SECRETS -> secretPrefs
        item.inCopyPrefs -> copy
        else -> tunnel
    }

    private fun raw(item: Item): Any? {
        val value = prefs(item).all[item.key]
        return when (item.kind) {
            Kind.TEXT -> value as? String
            Kind.FLAG -> value as? Boolean
            Kind.NUMBER -> value as? Int
        }
    }

    /** Null when it is not there, [Invalid] when it cannot be a value of the item. */
    private fun fileValue(json: JSONObject, item: Item): Any? {
        val holder = if (item.section == null) {
            json
        } else {
            json.optJSONObject(item.section) ?: return if (json.has(item.section)) Invalid else null
        }
        val value = holder.opt(item.name) ?: return null
        val typed = typed(item.kind, value)
        return if (typed != null && item.valid(typed)) typed else Invalid
    }

    /** Keys beside the known ones stay; a section that is not an object is made anew. */
    private fun put(json: JSONObject, item: Item, value: Any) {
        val holder = if (item.section == null) {
            json
        } else {
            json.optJSONObject(item.section) ?: JSONObject().also { json.put(item.section, it) }
        }
        holder.put(item.name, value)
    }

    private fun bytes(json: JSONObject) = (json.toString(2) + "\n").toByteArray()

    private fun digest(value: Any?): String = sha256(
        when (value) {
            null -> "-"
            is String -> "s:$value"
            is Boolean -> "b:$value"
            else -> "i:$value"
        }.toByteArray(),
    )

    /** So that no secret is repeated in `local/`. */
    private fun sha256(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    private enum class Place { SETTINGS, SECRETS, DEVICE }

    private enum class Kind { TEXT, FLAG, NUMBER }

    private object Invalid

    /** [path]: `section.name` in [place]'s file. [key]: in SharedPreferences. */
    private class Item(
        val place: Place,
        val path: String,
        val key: String,
        val kind: Kind,
        /** Written at the move when SharedPreferences has none; null: the key is left out. */
        val default: Any?,
        val inCopyPrefs: Boolean = false,
        val valid: (Any) -> Boolean = { true },
    ) {
        val section: String? = if ('.' in path) path.substringBefore('.') else null
        val name: String = path.substringAfter('.')
    }

    companion object {
        const val DIR = "3pino-works/pinohub"
        private const val TAILSCALE_STATE = "tailscale-state"

        private const val STATE_FILE = "tailscaled.state"
        private const val RECORD = "migration-state.json"

        /** In `local/`, once the old folder is being removed. The PC writes the same file. */
        private const val RETIRED = "old-places.json"
        private const val SCHEMA = "schemaVersion"
        private const val SCHEMA_VERSION = 1

        /** Recorded in `local/migration-state.json` once everything is placed. Never change it. */
        private const val SETTINGS_ID = "settings"

        // The keys of local/state.json
        private const val SEEN = "prefs"
        private const val TAILNET = "tailnet"

        private const val ONBOARDED = "onboarded"
        private const val TAG = "DataFolder"
        private val LOCK = Any()

        @Volatile
        private var failure: String? = null

        private val defaults = TunnelOptions()

        private val ITEMS = listOf(
            Item(Place.SETTINGS, "server_url", "server_url", Kind.TEXT, "") { isAddress(it as String) },
            Item(Place.SETTINGS, "beta", "beta", Kind.FLAG, false),
            Item(Place.SETTINGS, ONBOARDED, ONBOARDED, Kind.FLAG, null),
            Item(Place.SETTINGS, "tunnel.hostname", "hostname", Kind.TEXT, defaults.hostname),
            Item(Place.SETTINGS, "tunnel.controlUrl", "control_url", Kind.TEXT, defaults.controlUrl),
            Item(Place.SETTINGS, "tunnel.useAdguard", "use_adguard", Kind.FLAG, defaults.useAdguard),
            Item(Place.SETTINGS, "tunnel.proxyPort", "proxy_port", Kind.NUMBER, defaults.proxyPort) { isPort(it as Int) },
            Item(Place.SETTINGS, "tunnel.exitEnabled", "exit_enabled", Kind.FLAG, defaults.exitEnabled),
            Item(Place.SETTINGS, "tunnel.exitHost", "exit_host", Kind.TEXT, defaults.exitHost),
            Item(Place.SETTINGS, "tunnel.exitPort", "exit_port", Kind.NUMBER, defaults.exitPort) { isPort(it as Int) },
            Item(Place.SETTINGS, "tunnel.powerMode", "power_mode", Kind.TEXT, defaults.powerMode) {
                (it as String) in TunnelOptions.POWER_MODES
            },
            Item(Place.SETTINGS, "tunnel.excludedDomains", "excluded_domains", Kind.TEXT, defaults.excludedDomains),
            Item(Place.SETTINGS, "display.scale", "display_scale", Kind.NUMBER, DisplayChoices.SCALES.first()) {
                (it as Int) in DisplayChoices.SCALES
            },
            Item(Place.SETTINGS, "display.hz", "display_hz", Kind.NUMBER, null) { (it as Int) in DisplayChoices.RATES },
            Item(Place.SETTINGS, "display.orientation", "display_orientation", Kind.TEXT, DisplayOrientation.DEVICE) {
                (it as String) in DisplayOrientation.ALL
            },
            Item(Place.SETTINGS, "copy_auto_send", "wanted", Kind.FLAG, false, inCopyPrefs = true),
            Item(Place.SECRETS, "authKey", "auth_key", Kind.TEXT, defaults.authKey),
            Item(Place.SECRETS, "exitUser", "exit_user", Kind.TEXT, defaults.exitUser),
            Item(Place.SECRETS, "exitPassword", "exit_password", Kind.TEXT, defaults.exitPassword),
            Item(Place.SECRETS, "adguardPassword", "adguard_pw", Kind.TEXT, ""),
            Item(Place.SECRETS, "adguardVpnPassword", "adguard_vpn_pw", Kind.TEXT, ""),
            Item(Place.DEVICE, "device_id", "device_id", Kind.TEXT, null) { (it as String).isNotEmpty() },
            Item(Place.DEVICE, "autostart", "start_on_boot", Kind.FLAG, false),
            Item(Place.DEVICE, "sync_mobile", "sync_mobile", Kind.FLAG, null),
        )

        private val SECRET_KEYS = ITEMS.filter { it.place == Place.SECRETS }.map { it.key }

        private fun isPort(port: Int) = port in 1..65535

        private fun typed(kind: Kind, value: Any?): Any? = when (kind) {
            Kind.TEXT -> value as? String
            Kind.FLAG -> value as? Boolean
            Kind.NUMBER -> (value as? Number)?.takeIf { it.toDouble() == it.toInt().toDouble() }?.toInt()
        }

        /**
         * What of settings.jsonc is in the copy in the shared storage: all of it but `onboarded`, which says how far
         * the setup of this install got. Only values the screen could have saved are taken from the copy.
         */
        internal val sharedSpec: Spec by lazy {
            val shared = ITEMS.filter { it.place == Place.SETTINGS && it.key != ONBOARDED }
            val fresh = JSONObject().put(SCHEMA, SCHEMA_VERSION)
            for (item in shared) {
                val value = item.default ?: continue
                val section = item.section
                val holder = if (section == null) fresh else fresh.optJSONObject(section) ?: JSONObject().also { fresh.put(section, it) }
                holder.put(item.name, value)
            }
            Spec(
                items = shared.map { item ->
                    SharedItem(item.path, valid = { value ->
                        val typed = typed(item.kind, value)
                        // A port below 1024 cannot be opened by an app
                        typed != null && item.valid(typed) && (item.key != "proxy_port" || typed as Int >= 1024)
                    })
                },
                defaults = fresh.toString(),
                exclude = setOf(ONBOARDED),
            )
        }

        /** Empty, or an `http` / `https` address: what the other apps read too. */
        private fun isAddress(url: String) =
            url.isEmpty() || ((url.startsWith("http://") || url.startsWith("https://")) && PushProtocol.normalizeServer(url) != null)

        fun root(filesDir: File) = File(filesDir, DIR)

        /**
         * Whether the files are in the unified folder. A record that cannot be read says so too: it is written only
         * once everything is placed, and the old folder is not what was last used.
         */
        fun moved(filesDir: File): Boolean {
            val record = File(root(filesDir), "local/$RECORD")
            if (!record.exists()) return false
            val ids = runCatching {
                val json = JSONObject(record.readText())
                if (json.optInt(SCHEMA, SCHEMA_VERSION) > SCHEMA_VERSION) return true
                json.getJSONArray("migratedIds")
            }.getOrElse { return true }
            return (0 until ids.length()).any { ids.optString(it) == SETTINGS_ID }
        }

        fun describe(filesDir: File): String = when {
            moved(filesDir) -> "files/$DIR"
            else -> "old folder, files/tunnel" + (failure?.let { " (the move failed: $it)" } ?: "")
        }

        private fun of(context: Context): DataFolder {
            val app = context.applicationContext
            return DataFolder(
                app.filesDir,
                app.getSharedPreferences(TunnelSettings.PREFS, Context.MODE_PRIVATE),
                app.getSharedPreferences(CopySettings.PREFS, Context.MODE_PRIVATE),
                app.getSharedPreferences(TunnelSettings.SECRET_PREFS, Context.MODE_PRIVATE),
                info = { AppLog.i(TAG, it, change = true) },
                warn = { AppLog.w(TAG, it, change = true) },
            )
        }

        fun start(context: Context) = of(context).start()

        fun sync(context: Context) = of(context).sync()

        fun <T> syncWith(context: Context, share: (File) -> T): T? = of(context).syncWith(share)
    }
}
