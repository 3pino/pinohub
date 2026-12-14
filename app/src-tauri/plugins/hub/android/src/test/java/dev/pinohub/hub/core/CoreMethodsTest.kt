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
        for (name in listOf("TunnelService", "TunnelSettings", "PushClient", "Diagnostics", "Clips.", "Report.", "Libbox", "ShizukuShell.state", "ShizukuShell.exec")) {
            assertTrue("HubPlugin uses $name", !text.contains(name))
        }
    }

    @Test
    fun theServiceIntentsMatchTheService() {
        val service = source("tunnel/TunnelService.kt")
        assertTrue(service.contains("package dev.pinohub.hub.tunnel"))
        assertTrue(service.contains("class TunnelService"))
        assertEquals("dev.pinohub.hub.tunnel.TunnelService", Core.SERVICE)
    }
}
