package dev.pinohub.hub.data

import android.content.Context
import android.content.ContextWrapper
import android.content.SharedPreferences
import dev.pinohub.hub.tunnel.AdGuardBackup
import dev.pinohub.hub.tunnel.TunnelOptions
import dev.pinohub.hub.tunnel.TunnelPaths
import dev.pinohub.hub.tunnel.TunnelSettings
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files
import java.nio.file.attribute.PosixFilePermissions
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import kotlin.concurrent.thread

/** The move to `files/3pino-works/pinohub/` and the copy in SharedPreferences (development/data.md, "Android"). */
class DataFolderTest {
    private val files: File = Files.createTempDirectory("pinohub-data").toFile()
    private val tunnel = FakePrefs()
    private val copy = FakePrefs()
    private val secretPrefs = FakePrefs()
    private val log = CopyOnWriteArrayList<String>()

    private val root = File(files, "3pino-works/pinohub")
    private val settings = File(root, "settings.jsonc")
    private val secrets = File(root, "secrets/tunnel-auth.json")
    private val device = File(root, "local/device.json")
    private val record = File(root, "local/migration-state.json")
    private val oldState = File(files, "tunnel/tailscale/tailscaled.state")
    private val newState = File(root, "secrets/tailscale-state/tailscaled.state")

    private val secretValues = listOf("tskey-auth-SECRET1", "exit-user-SECRET2", "exit-pass-SECRET3", "adg-SECRET4", "vpn-SECRET5", "node-key-SECRET6")

    /** The keys of the secrets in SharedPreferences, in the order of [secretValues], and their names in the file. */
    private val secretKeys = listOf("auth_key", "exit_user", "exit_password", "adguard_pw", "adguard_vpn_pw")
    private val secretNames = listOf("authKey", "exitUser", "exitPassword", "adguardPassword", "adguardVpnPassword")
    private val oldLogin = state(secretValues[5])

    @After
    fun cleanUp() {
        files.deleteRecursively()
    }

    private fun folder() = DataFolder(files, tunnel, copy, secretPrefs, info = { log.add(it) }, warn = { log.add(it) })

    private fun start() = folder().start()

    private fun json(file: File) = JSONObject(file.readText())

    private fun asides(dir: File) = dir.list().orEmpty().filter { ".before-migration-" in it || ".broken-" in it }

    /** A Tailscale state file as the core writes it: the machine's key, and the login once signed in. */
    private fun state(login: String?): String {
        val json = JSONObject().put("_machinekey", "machine")
        if (login != null) json.put("profile-1a2b", login)
        return json.toString()
    }

    /** Writes [file] as if [minutes] from now: the takeover compares the times of the two state files. */
    private fun writeAt(file: File, text: String, minutes: Int) {
        file.parentFile!!.mkdirs()
        file.writeText(text)
        assertTrue(file.setLastModified(System.currentTimeMillis() + minutes * 60_000L))
    }

    /** The settings and the node's state as a version from before the unified folder keeps them. */
    private fun oldInstall() {
        tunnel.values.putAll(
            mapOf(
                "auth_key" to secretValues[0],
                "exit_user" to secretValues[1],
                "exit_password" to secretValues[2],
                "adguard_pw" to secretValues[3],
                "adguard_vpn_pw" to secretValues[4],
                "hostname" to "pixel",
                "control_url" to "https://hs.example",
                "use_adguard" to false,
                "proxy_port" to 1999,
                "exit_enabled" to false,
                "exit_host" to "10.0.0.1",
                "exit_port" to 2080,
                "power_mode" to "derp",
                "excluded_domains" to "example.com\nexample.org",
                "server_url" to "http://100.1.2.3:8100",
                "beta" to true,
                "display_scale" to 50,
                "display_orientation" to "portrait",
                "start_on_boot" to true,
                "want_running" to true,
                "device_id" to "device-123",
                "push_last_seq" to 42L,
            ),
        )
        copy.values["wanted"] = true
        oldState.parentFile!!.mkdirs()
        oldState.writeText(oldLogin)
        File(oldState.parentFile, "tailscaled.log1.txt").writeText("a log")
        File(oldState.parentFile, "certs").mkdirs()
        File(oldState.parentFile, "certs/a.crt").writeText("cert")
        File(files, "tunnel/core.log").writeText("old log")
    }

    /** What the version before this one leaves: the files moved, the secrets still with the settings. */
    private fun movedByTheVersionBefore() {
        oldInstall()
        start()
        tunnel.values.putAll(secretPrefs.values)
        secretPrefs.values.clear()
    }

    @Test
    fun aFreshInstallUsesTheNewFolder() {
        assertFalse(DataFolder.moved(files))
        assertEquals(File(files, "tunnel/tailscale"), TunnelPaths.of(files).tailscaleState)
        assertNull(TunnelPaths.leftBehind(files))

        start()

        assertTrue(DataFolder.moved(files))
        assertEquals(File(root, "secrets/tailscale-state"), TunnelPaths.of(files).tailscaleState)
        assertEquals(File(files, "tunnel/core.log"), TunnelPaths.leftBehind(files)?.log)
        assertEquals("""["settings"]""", json(record).getJSONArray("migratedIds").toString())
        val s = json(settings)
        for (key in listOf("schemaVersion", "server_url", "beta", "tunnel", "display", "copy_auto_send")) {
            assertTrue("no $key", s.has(key))
        }
        // Not known: TunnelSettings decides it, as before (a device that joined the tailnet is set up)
        assertFalse(s.has("onboarded"))
        assertFalse(tunnel.contains("onboarded"))
        assertEquals(1081, s.getJSONObject("tunnel").getInt("proxyPort"))
        assertEquals("", json(secrets).getString("authKey"))
        assertFalse(json(device).has("device_id"))
        // Nothing of the node: the core makes it
        assertFalse(File(root, "secrets/tailscale-state").exists())
    }

    @Test
    fun theOldSettingsAndTheNodesStateMove() {
        oldInstall()
        val before = HashMap(tunnel.values)

        start()

        assertTrue(DataFolder.moved(files))
        val s = json(settings)
        assertEquals("http://100.1.2.3:8100", s.getString("server_url"))
        assertTrue(s.getBoolean("beta"))
        // No flag was saved: a device that joined the tailnet is set up
        assertTrue(s.getBoolean("onboarded"))
        assertTrue(s.getBoolean("copy_auto_send"))
        val t = s.getJSONObject("tunnel")
        assertEquals("pixel", t.getString("hostname"))
        assertEquals("https://hs.example", t.getString("controlUrl"))
        assertFalse(t.getBoolean("useAdguard"))
        assertEquals(1999, t.getInt("proxyPort"))
        assertFalse(t.getBoolean("exitEnabled"))
        assertEquals("10.0.0.1", t.getString("exitHost"))
        assertEquals(2080, t.getInt("exitPort"))
        assertEquals("derp", t.getString("powerMode"))
        assertEquals("example.com\nexample.org", t.getString("excludedDomains"))
        val d = s.getJSONObject("display")
        assertEquals(50, d.getInt("scale"))
        assertEquals("portrait", d.getString("orientation"))
        val a = json(secrets)
        assertEquals(secretValues.take(5), secretNames.map { a.getString(it) })
        assertEquals("device-123", json(device).getString("device_id"))
        assertTrue(json(device).getBoolean("autostart"))
        assertEquals(oldLogin, newState.readText())
        assertEquals("cert", File(newState.parentFile, "certs/a.crt").readText())
        assertFalse(File(newState.parentFile, "tailscaled.log1.txt").exists())
        // The old folder and the copy stay as they were, but the secrets have a file of their own and the `onboarded`
        // flag is now written
        assertEquals(oldLogin, oldState.readText())
        assertTrue(File(oldState.parentFile, "tailscaled.log1.txt").exists())
        assertEquals(before - secretKeys + ("onboarded" to true), HashMap(tunnel.values))
        assertEquals(secretKeys.zip(secretValues).toMap(), HashMap(secretPrefs.values))
        // Only the app reads the secrets
        assertEquals("rw-------", mode(secrets))
        assertEquals("rw-------", mode(newState))
        assertEquals("rwx------", mode(File(root, "secrets")))
    }

    @Test
    fun aSecondStartCopiesNothingAgain() {
        oldInstall()
        start()
        newState.writeText("written by the core since")
        val written = settings.readText()

        start()

        assertEquals("written by the core since", newState.readText())
        assertEquals(written, settings.readText())
        assertEquals(emptyList<String>(), asides(root) + asides(File(root, "secrets")))
    }

    @Test
    fun whatIsSavedOrEditedReachesTheOtherSide() {
        oldInstall()
        start()
        // Saved by the screen: in SharedPreferences
        tunnel.values["server_url"] = "http://100.9.9.9:8100"
        secretPrefs.values["auth_key"] = ""
        copy.values["wanted"] = false
        // Edited in the files
        settings.writeText(json(settings).also { it.getJSONObject("tunnel").put("hostname", "edited") }.toString())
        secrets.writeText(json(secrets).put("exitPassword", "edited-password").toString())

        folder().sync()

        assertEquals("http://100.9.9.9:8100", json(settings).getString("server_url"))
        assertFalse(json(settings).getBoolean("copy_auto_send"))
        assertEquals("", json(secrets).getString("authKey"))
        assertEquals("edited-password", secretPrefs.values["exit_password"])
        assertTrue(secretKeys.none { it in tunnel.values })
        assertEquals("edited", tunnel.values["hostname"])
        assertEquals("edited", json(settings).getJSONObject("tunnel").getString("hostname"))
    }

    @Test
    fun afterAnOlderVersionOnlyWhatItChangedIsTaken() {
        oldInstall()
        start()
        // This version's side moved on: a hand edit, and the node's state
        settings.writeText(json(settings).put("beta", false).toString())
        newState.writeText("newer state of this version")
        folder().sync()
        // Edited again after the last sync: the file has a value the copy does not
        settings.writeText(json(settings).also { it.getJSONObject("tunnel").put("exitPort", 3080) }.toString())
        // An older version runs: it saves another host name, the rest as it reads it
        tunnel.values["hostname"] = "from-the-old-version"

        start()

        assertEquals("from-the-old-version", json(settings).getJSONObject("tunnel").getString("hostname"))
        assertEquals(3080, tunnel.values["exit_port"])
        assertEquals(false, tunnel.values["beta"])
        // It did not sign in again: the state in use stays
        assertEquals("newer state of this version", newState.readText())
    }

    @Test
    fun onlyASignInWithAnOlderVersionIsTaken() {
        // Moved before anyone signed in: no node state
        start()
        writeAt(newState, state("this version"), 1)
        // An older version runs once: its core only makes a state file, with no login
        for ((minutes, made) in listOf(2 to "{}", 3 to state(null))) {
            writeAt(oldState, made, minutes)
            startWithTheOldFolderToCome()
            assertEquals(state("this version"), newState.readText())
        }
        // It signs in there, after this version wrote its state
        writeAt(oldState, state("the older version"), 4)
        start()
        assertEquals(state("the older version"), newState.readText())
    }

    @Test
    fun aTakeoverTriedAgainNeverBringsBackAnOlderLogin() {
        oldInstall()
        start()
        // The older version signs in again; taking that over fails
        writeAt(oldState, state("the older version"), 1)
        val unreadable = File(oldState.parentFile, "unreadable")
        Files.createSymbolicLink(unreadable.toPath(), File(files, "nothing").toPath())
        start()
        assertEquals(oldLogin, newState.readText())
        // Nothing of the old folder is removed while it is not taken over
        assertTrue(File(files, "tunnel/core.log").exists())
        // Signed in with this version meanwhile: the next try keeps that
        writeAt(newState, state("this version"), 2)
        unreadable.delete()
        start()
        assertEquals(state("this version"), newState.readText())
    }

    @Test
    fun whenTheLastSyncIsNotKnownTheCopyWins() {
        oldInstall()
        start()
        // Saved by the screen, and what the last sync saw is lost before the next one
        tunnel.values["server_url"] = "http://100.9.9.9:8100"
        File(root, "local/state.json").writeText("{")

        folder().sync()

        assertEquals("http://100.9.9.9:8100", tunnel.values["server_url"])
        assertEquals("http://100.9.9.9:8100", json(settings).getString("server_url"))
    }

    @Test
    fun anUpdateKeepsTheSecretsAndTakesThemOutOfTheBackedUpFile() {
        movedByTheVersionBefore()
        val file = secrets.readText()
        val others = HashMap(tunnel.values) - secretKeys

        start()

        assertEquals(others, HashMap(tunnel.values))
        assertEquals(secretKeys.zip(secretValues).toMap(), HashMap(secretPrefs.values))
        assertEquals(file, secrets.readText())
    }

    @Test
    fun anOlderVersionThatDidNotFindASecretDoesNotClearIt() {
        oldInstall()
        start()
        // It saves its settings with the secrets it does not find empty, but for one that the user types again
        for (key in secretKeys) tunnel.values[key] = ""
        tunnel.values["exit_password"] = "typed-again"

        start()

        assertEquals(secretValues[0], secretPrefs.values["auth_key"])
        assertEquals(secretValues[0], json(secrets).getString("authKey"))
        assertEquals("typed-again", json(secrets).getString("exitPassword"))
        assertEquals("typed-again", secretPrefs.values["exit_password"])
        assertTrue(secretKeys.none { it in tunnel.values })
    }

    @Test
    fun aSecretClearedByTheVersionBeforeStaysCleared() {
        oldInstall()
        start()
        // Back on the version before this one, the auth key is cleared: its copy and the file say so, and what this
        // version stored stays as it was
        secretPrefs.values["auth_key"] = ""
        folder().sync()
        secretPrefs.values["auth_key"] = secretValues[0]
        tunnel.values["auth_key"] = ""

        start()

        assertEquals("", json(secrets).getString("authKey"))
        assertEquals("", secretPrefs.values["auth_key"])
    }

    @Test
    fun afterARestoreOnlyTheSecretsAreMissing() {
        oldInstall()
        start()
        // A backup or a transfer brings the copy and settings.jsonc, and none of what is excluded
        for (excluded in listOf("secrets", "local", "logs")) File(root, excluded).deleteRecursively()
        File(files, "tunnel").deleteRecursively()
        secretPrefs.values.clear()
        val values = HashMap(tunnel.values)

        start()

        assertTrue(DataFolder.moved(files))
        assertEquals(values, HashMap(tunnel.values))
        for (name in secretNames) assertEquals("", json(secrets).getString(name))
        assertEquals(secretKeys.associateWith { "" }, HashMap(secretPrefs.values))
        assertEquals("device-123", json(device).getString("device_id"))
        assertEquals("http://100.1.2.3:8100", json(settings).getString("server_url"))
        assertTrue(json(settings).getBoolean("onboarded"))
        // No state of the node is made up: it signs in again
        assertFalse(newState.parentFile!!.exists())
    }

    @Test
    fun whatAKilledMoveLeftDoesNotWin() {
        oldInstall()
        // The process ended after placing the state and the secrets, before the record
        writeAt(newState, state("half"), 1)
        writeAt(File(root, "secrets/tailscale-state.moving/tailscaled.state"), "{", 1)
        secrets.writeText(JSONObject().put("authKey", "tskey-auth-OLDER").toString())
        settings.writeText(JSONObject().put("server_url", "http://100.2.2.2:8100").toString())

        start()

        assertTrue(DataFolder.moved(files))
        assertEquals(oldLogin, newState.readText())
        assertEquals(secretValues[0], json(secrets).getString("authKey"))
        assertEquals("http://100.1.2.3:8100", json(settings).getString("server_url"))
        assertFalse(File(root, "secrets/tailscale-state.moving").exists())
    }

    @Test
    fun aMoveThatFailsKeepsTheOldFolderAndIsTriedAgain() {
        oldInstall()
        // The settings cannot be placed: the state and the secrets are already there by then
        File(settings, "in the way").mkdirs()
        val before = HashMap(tunnel.values)

        start()

        assertFalse(DataFolder.moved(files))
        assertFalse(record.exists())
        assertEquals(File(files, "tunnel/tailscale"), TunnelPaths.of(files).tailscaleState)
        // The secrets are read from their own file from here on, moved or not
        assertEquals(before - secretKeys, HashMap(tunnel.values))
        assertEquals(secretKeys.zip(secretValues).toMap(), HashMap(secretPrefs.values))
        assertEquals(oldLogin, oldState.readText())
        // Nothing stays that would be taken for the node's state later
        assertFalse(File(root, "secrets/tailscale-state").exists())
        assertFalse(File(root, "secrets/tailscale-state.moving").exists())
        assertTrue(DataFolder.describe(files).contains("old folder"))
        // What is saved meanwhile is what moves
        folder().sync()
        tunnel.values["hostname"] = "saved-while-old"
        oldState.writeText("the old state, changed since")
        settings.deleteRecursively()

        start()

        assertTrue(DataFolder.moved(files))
        assertEquals("saved-while-old", json(settings).getJSONObject("tunnel").getString("hostname"))
        assertEquals(secretValues.take(5), secretNames.map { json(secrets).getString(it) })
        assertEquals("the old state, changed since", newState.readText())
    }

    @Test
    fun aNodeStateThatCannotBeReadStopsTheMove() {
        oldInstall()
        Files.createSymbolicLink(File(oldState.parentFile, "broken").toPath(), File(files, "nothing").toPath())

        start()

        assertFalse(DataFolder.moved(files))
        assertFalse(File(root, "secrets/tailscale-state").exists())
        assertFalse(settings.exists())
    }

    @Test
    fun brokenFilesNeverLookLikeNoSettings() {
        oldInstall()
        start()
        val values = HashMap(tunnel.values)
        settings.writeText("{ \"server_url\": ")
        secrets.writeText("garbage ${secretValues[0]}")

        folder().sync()

        assertEquals(values, HashMap(tunnel.values))
        assertEquals("http://100.1.2.3:8100", json(settings).getString("server_url"))
        assertEquals(1, json(settings).getInt("schemaVersion"))
        assertEquals(secretValues[0], json(secrets).getString("authKey"))
        // The settings that were there are kept; the secrets are not copied aside
        assertEquals("{ \"server_url\": ", File(root, asides(root).single()).readText())
        assertEquals(emptyList<String>(), asides(File(root, "secrets")))

        // A value the file cannot have stays in the file, and the copy stays in use
        settings.writeText(json(settings).also { it.getJSONObject("tunnel").put("proxyPort", "many") }.toString())
        folder().sync()
        assertEquals(1999, tunnel.values["proxy_port"])
        assertEquals("many", json(settings).getJSONObject("tunnel").getString("proxyPort"))
        // ... until the screen saves another one
        tunnel.values["proxy_port"] = 2999
        folder().sync()
        assertEquals(2999, json(settings).getJSONObject("tunnel").getInt("proxyPort"))

        // A record that cannot be read does not bring back the old folder, and says so
        record.writeText("{")
        start()
        assertTrue(DataFolder.moved(files))
        assertTrue(log.any { "migration-state.json cannot be read" in it })
    }

    @Test
    fun startsAtTheSameTimeMoveOnce() {
        oldInstall()
        val go = CountDownLatch(1)
        val threads = (1..8).map {
            thread {
                go.await()
                start()
            }
        }
        go.countDown()
        threads.forEach { it.join() }

        assertTrue(DataFolder.moved(files))
        assertEquals(1, log.count { it.startsWith("moved ") })
        assertEquals(oldLogin, newState.readText())
        assertEquals(emptyList<String>(), asides(root) + asides(File(root, "secrets")) + asides(File(root, "local")))
    }

    @Test
    fun noSecretReachesTheSettingsTheRecordsOrTheLog() {
        oldInstall()
        File(settings, "in the way").mkdirs()
        start()
        settings.deleteRecursively()
        start()
        secretPrefs.values["auth_key"] = "tskey-auth-SECRET7"
        folder().sync()
        secrets.writeText("garbage ${secretValues[2]}")
        settings.writeText("garbage")
        folder().sync()

        assertNotEquals(0, log.size)
        val open = listOf(settings, device, record, File(root, "local/state.json"))
        for (secret in secretValues + "tskey-auth-SECRET7") {
            for (file in open) assertFalse("$secret in ${file.name}", file.readText().contains(secret))
            assertFalse("$secret in the log", log.any { it.contains(secret) })
        }
    }

    @Test
    fun theScreensSavesKeepTheSecretsInTheFileTheBackupLeavesOut() {
        val context = FakeContext(mapOf(TunnelSettings.PREFS to tunnel, TunnelSettings.SECRET_PREFS to secretPrefs))
        val saved = TunnelSettings(context)

        saved.options = TunnelOptions(
            authKey = secretValues[0],
            exitUser = secretValues[1],
            exitPassword = secretValues[2],
        )
        saved.adguardPassword = secretValues[3]
        saved.adguardVpnPassword = secretValues[4]

        assertEquals(secretKeys.zip(secretValues).toMap(), HashMap(secretPrefs.values))
        assertTrue(secretValues.none { it in tunnel.values.values })
        val read = TunnelSettings(context)
        assertEquals(
            secretValues.take(5),
            listOf(read.options.authKey, read.options.exitUser, read.options.exitPassword, read.adguardPassword, read.adguardVpnPassword),
        )
    }

    @Test
    fun theBackupLeavesTheKeysAndThePasswordsBehind() {
        val res = File("src/main/res/xml")
        val extraction = File(res, "pinohub_data_extraction_rules.xml").readText()
        val sections = listOf(
            extraction.substringAfter("<cloud-backup>").substringBefore("</cloud-backup>"),
            extraction.substringAfter("<device-transfer>").substringBefore("</device-transfer>"),
            File(res, "pinohub_backup_rules.xml").readText().substringAfter("<full-backup-content>"),
        )
        // Where the node's key, the auth key and the core's logs are, old and new, relative to the files dir
        val base = File("/files")
        val kept = listOf(TunnelPaths(base), TunnelPaths.unified(DataFolder.root(base)))
            .flatMap { listOf(it.tailscaleState, it.base, it.log) } + File(DataFolder.root(base), "secrets/tunnel-auth.json")
        for (section in sections) {
            val excluded = Regex("""<exclude domain="file" path="([^"]+)" />""").findAll(section).map { it.groupValues[1] }.toList()
            for (file in kept) {
                val path = file.toRelativeString(base)
                assertTrue("$path is backed up", excluded.any { path == it || path.startsWith("$it/") })
            }
            // The copy of the secrets, and AdGuard's fixed settings where they are in pinohub's own folder
            for (other in listOf(
                """domain="sharedpref" path="${TunnelSettings.SECRET_PREFS}.xml" """,
                """domain="external" path="${AdGuardBackup.FIXED_FILE}" """,
            )) {
                assertTrue("$other is backed up", section.contains("<exclude $other/>"))
            }
        }
        val app = File("../../../gen/android/app/src/main/AndroidManifest.xml").readText()
        assertTrue(app.contains("android:dataExtractionRules=\"@xml/pinohub_data_extraction_rules\""))
        assertTrue(app.contains("android:fullBackupContent=\"@xml/pinohub_backup_rules\""))
    }

    @Test
    fun theSharedCopySeesWhatTheScreenSavedAndItsChangesReachTheApp() {
        start()
        tunnel.values["server_url"] = "http://100.1.2.3:8100"

        val result = folder().syncWith { file ->
            assertEquals(settings, file)
            assertEquals("http://100.1.2.3:8100", json(file).getString("server_url"))
            file.writeText(json(file).put("server_url", "http://100.9.9.9:8100").toString())
            "shared"
        }

        assertEquals("shared", result)
        assertEquals("http://100.9.9.9:8100", tunnel.values["server_url"])
    }

    @Test
    fun nothingIsSharedBeforeTheMove() {
        assertNull(folder().syncWith { "shared" })
    }

    @Test
    fun onlySettingsAreSharedAndOnlyValuesTheScreenCouldSaveAreTaken() {
        val valid = DataFolder.sharedSpec.items.associate { it.path to it.valid }
        assertTrue("server_url" in valid && "tunnel.hostname" in valid && "copy_auto_send" in valid)
        for (path in listOf("onboarded", "authKey", "exitPassword", "device_id", "autostart")) {
            assertFalse(path, path in valid)
        }
        assertTrue(valid.getValue("tunnel.proxyPort")(java.math.BigDecimal(1081)))
        assertFalse(valid.getValue("tunnel.proxyPort")(java.math.BigDecimal(80)))
        assertTrue(valid.getValue("server_url")("http://100.1.2.3:8100"))
        assertFalse(valid.getValue("server_url")("100.1.2.3:8100"))
        assertFalse(valid.getValue("beta")("true"))
        assertEquals("", JSONObject(DataFolder.sharedSpec.defaults).getString("server_url"))
    }

    /** A start after which the old folder counts as not removed yet: an older version can still run and be taken over. */
    private fun startWithTheOldFolderToCome() {
        start()
        File(root, "local/old-places.json").delete()
    }

    /** What a version before leaves in `files/tunnel/` besides the node's state and the log. */
    private fun oldCoreFiles() {
        val names = listOf(
            "configuration.json", "core.prev.log", "core.lost.1.log", "core.running", "command.sock", "cache.db",
            "CrashReport-pinohub.log", "crash_reports/1/configuration.json", "oom_reports/1/configuration.json",
            "tmp/a",
        )
        for (name in names) {
            val file = File(files, "tunnel/$name")
            file.parentFile!!.mkdirs()
            file.writeText(secretValues[0])
        }
        File(files, "tunnel/Taildrop").mkdirs()
    }

    @Test
    fun aReceivedFileStaysInTheOldFolder() {
        oldInstall()
        oldCoreFiles()
        File(files, "tunnel/Taildrop/photo.jpg").writeText("mine")
        start()

        start()

        assertEquals(listOf("Taildrop"), File(files, "tunnel").list()!!.sorted())
        assertTrue(File(files, "tunnel/Taildrop/photo.jpg").exists())
        // Said once: a later start removes nothing
        start()
        assertEquals(1, log.count { it.startsWith("files/tunnel:") })
    }

    @Test
    fun theStartAfterTheMoveRemovesTheOldFolder() {
        oldInstall()
        oldCoreFiles()
        start()
        assertTrue(File(files, "tunnel/configuration.json").exists())

        start()

        assertFalse(File(files, "tunnel").exists())
        assertEquals(oldLogin, newState.readText())
        assertEquals(secretValues[0], json(secrets).getString("authKey"))
        assertFalse(log.any { secretValues[0] in it })
    }

    @Test
    fun whatTheNewFilesDoNotHoldStaysInTheOldFolder() {
        oldInstall()
        oldCoreFiles()
        start()
        // Signed out since, and the settings cannot be read
        newState.writeText(state(null))
        settings.delete()
        File(settings, "in the way").mkdirs()

        start()

        assertEquals(listOf("configuration.json", "tailscale"), File(files, "tunnel").list()!!.sorted())
    }

    @Test
    fun nothingIsRemovedWithoutAReadableRecord() {
        oldInstall()
        oldCoreFiles()
        start()
        record.writeText("{")

        start()

        assertTrue(File(files, "tunnel/configuration.json").exists())
        assertTrue(oldState.exists())
        assertFalse(File(root, "local/old-places.json").exists())
    }

    @Test
    fun aLinkInTheOldFolderIsNotFollowed() {
        oldInstall()
        start()
        val outside = File(files, "outside")
        outside.mkdirs()
        File(outside, "mine").writeText("x")
        val linked = File(files, "tunnel/crash_reports").toPath()
        Files.createSymbolicLink(linked, outside.toPath())
        File(files, "tunnel/tmp").mkdirs()
        Files.createSymbolicLink(File(files, "tunnel/tmp/out").toPath(), outside.toPath())

        start()

        assertTrue(File(outside, "mine").exists())
        assertTrue(Files.isSymbolicLink(linked))
        assertFalse(File(files, "tunnel/tmp").exists())
    }

    @Test
    fun aLinkedOldFolderIsLeftWhole() {
        oldInstall()
        start()
        val elsewhere = File(files, "elsewhere")
        assertTrue(File(files, "tunnel").renameTo(elsewhere))
        Files.createSymbolicLink(File(files, "tunnel").toPath(), elsewhere.toPath())

        start()

        assertTrue(File(elsewhere, "core.log").exists())
        assertTrue(File(elsewhere, "tailscale/tailscaled.state").exists())
    }

    @Test
    fun whatCannotBeRemovedIsTriedAgain() {
        oldInstall()
        start()
        val locked = File(oldState.parentFile, "certs").toPath()
        Files.setPosixFilePermissions(locked, PosixFilePermissions.fromString("r-x------"))
        try {
            start()
            assertTrue(File(oldState.parentFile, "certs/a.crt").exists())
            assertFalse(File(files, "tunnel/core.log").exists())
        } finally {
            Files.setPosixFilePermissions(locked, PosixFilePermissions.fromString("rwx------"))
        }

        start()

        assertFalse(File(files, "tunnel").exists())
    }

    @Test
    fun nothingIsTakenOverOnceTheOldFolderWasRemoved() {
        oldInstall()
        start()
        start()
        // A version before runs again and signs in there
        writeAt(oldState, state("the older version"), 5)

        start()

        assertEquals(oldLogin, newState.readText())
        assertFalse(oldState.exists())
    }

    private fun mode(file: File) = PosixFilePermissions.toString(Files.getPosixFilePermissions(file.toPath()))

    /** As much of a Context as TunnelSettings' stored values need. */
    private class FakeContext(private val prefs: Map<String, SharedPreferences>) : ContextWrapper(null) {
        override fun getApplicationContext(): Context = this
        override fun getSharedPreferences(name: String?, mode: Int): SharedPreferences = prefs.getValue(name!!)
    }

    /** SharedPreferences in memory. */
    private class FakePrefs : SharedPreferences {
        val values = mutableMapOf<String, Any?>()

        override fun getAll(): MutableMap<String, *> = HashMap(values)
        override fun getString(key: String?, defValue: String?): String? = values[key] as? String ?: defValue

        @Suppress("UNCHECKED_CAST")
        override fun getStringSet(key: String?, defValues: MutableSet<String>?): MutableSet<String>? =
            values[key] as? MutableSet<String> ?: defValues
        override fun getInt(key: String?, defValue: Int): Int = values[key] as? Int ?: defValue
        override fun getLong(key: String?, defValue: Long): Long = values[key] as? Long ?: defValue
        override fun getFloat(key: String?, defValue: Float): Float = values[key] as? Float ?: defValue
        override fun getBoolean(key: String?, defValue: Boolean): Boolean = values[key] as? Boolean ?: defValue
        override fun contains(key: String?): Boolean = key in values

        override fun edit(): SharedPreferences.Editor = object : SharedPreferences.Editor {
            private val pending = mutableMapOf<String, Any?>()

            private fun put(key: String?, value: Any?): SharedPreferences.Editor {
                pending[key!!] = value
                return this
            }

            override fun putString(key: String?, value: String?): SharedPreferences.Editor = put(key, value)
            override fun putStringSet(key: String?, values: MutableSet<String>?): SharedPreferences.Editor = put(key, values)
            override fun putInt(key: String?, value: Int): SharedPreferences.Editor = put(key, value)
            override fun putLong(key: String?, value: Long): SharedPreferences.Editor = put(key, value)
            override fun putFloat(key: String?, value: Float): SharedPreferences.Editor = put(key, value)
            override fun putBoolean(key: String?, value: Boolean): SharedPreferences.Editor = put(key, value)
            override fun remove(key: String?): SharedPreferences.Editor = put(key, null)
            override fun clear(): SharedPreferences.Editor = this
            override fun commit(): Boolean {
                apply()
                return true
            }

            override fun apply() {
                for ((key, value) in pending) if (value == null) values.remove(key) else values[key] = value
            }
        }

        override fun registerOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) {}
        override fun unregisterOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) {}
    }
}
