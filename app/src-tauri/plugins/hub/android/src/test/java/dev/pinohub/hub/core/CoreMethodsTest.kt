package dev.pinohub.hub.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * The screen (HubPlugin) and the core (CoreApi) name their methods in strings: every name the
 * screen calls must be one the core answers, or the command fails only on a device.
 */
class CoreMethodsTest {
    private fun source(path: String) = File("src/main/java/dev/pinohub/hub/$path").readText()

    private fun called(): Set<String> {
        val text = source("HubPlugin.kt")
        val names = mutableSetOf<String>()
        Regex("""core\(invoke, "([a-z_]+)"""").findAll(text).forEach { names += it.groupValues[1] }
        Regex("""Core\.call\(activity, "([a-z_]+)"""").findAll(text).forEach { names += it.groupValues[1] }
        return names
    }

    private fun answered(): Set<String> =
        Regex("""^\s+"([a-z_]+)" ->""", RegexOption.MULTILINE).findAll(
            source("core/CoreApi.kt").substringAfter("fun call(").substringBefore("else -> throw"),
        ).map { it.groupValues[1] }.toSet()

    @Test
    fun everyMethodTheScreenCallsIsAnswered() {
        val called = called()
        assertTrue("found no calls: the pattern no longer matches HubPlugin", called.size > 20)
        assertEquals(emptySet<String>(), called - answered())
    }

    @Test
    fun theScreenDoesNotTouchTheCoresObjects() {
        // In the screen's process these are other, empty copies (or load the core's native library)
        val text = source("HubPlugin.kt")
        for (name in listOf("TunnelService", "TunnelSettings", "PushClient", "Diagnostics", "Clips.", "Report.", "Libbox", "ShizukuShell.state", "ShizukuShell.exec", "SyncCore", "SyncNative")) {
            assertTrue("HubPlugin uses $name", !text.contains(name))
        }
        // The settings and the data folder are the core's: it moves them once, so the processes can start in any order
        for (file in listOf("HubPlugin.kt", "diag/DiagBridge.kt")) {
            for (name in listOf("TunnelSettings", "CopySettings", "DataFolder", "TunnelPaths", "SharedPreferences(")) {
                assertTrue("$file uses $name", !source(file).contains(name))
            }
        }
    }

    @Test
    fun theHubsComponentsRunInTheCoresProcess() {
        // CoreProvider runs Hub.init (and the data folder's move) before the service and the receivers there
        val manifest = File("src/main/AndroidManifest.xml").readText()
        assertTrue(manifest.contains("dev.pinohub.hub.core.CoreProvider"))
        assertTrue(!manifest.contains("android:process="))
    }

    @Test
    fun theMoveIsWiredIn() {
        // Without these the files stay in the old folder while DataFolder's own tests still pass
        val init = source("Hub.kt").substringAfter("fun init(").substringBefore("val processName")
        assertTrue("Hub.init does not start the move", init.contains("DataFolder.start(app)"))
        // Everything takes the core's paths from TunnelPaths.of: the old folder or the unified one
        val direct = File("src/main/java").walk()
            .filter { it.extension == "kt" && it.name != "ConfigBuilder.kt" }
            .filter { Regex("""\bTunnelPaths\(""").containsMatchIn(it.readText()) }
            .map { it.name }
            .toList()
        assertEquals(emptyList<String>(), direct)
    }

    @Test
    fun theServiceIntentsMatchTheService() {
        val service = source("tunnel/TunnelService.kt")
        assertTrue(service.contains("package dev.pinohub.hub.tunnel"))
        assertTrue(service.contains("class TunnelService"))
        assertEquals("dev.pinohub.hub.tunnel.TunnelService", Core.SERVICE)
    }
}
