package dev.pinohub.hub.installer

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class SelfUpdateTest {
    @get:Rule val folder = TemporaryFolder()

    private val files get() = folder.root

    private fun ids(results: JSONArray) = (0 until results.length()).map { results.getJSONObject(it).getString("id") }

    @Test fun theNewVersionOpensTheScreenOnce() {
        SelfUpdate.askReopen(files, "0.3.0", now = 1_000)
        assertTrue(SelfUpdate.takeReopen(files, "0.4.0", now = 2_000))
        assertFalse(SelfUpdate.takeReopen(files, "0.4.0", now = 2_000))
    }

    @Test fun notTheSameVersionNorLongAfterwards() {
        SelfUpdate.askReopen(files, "0.3.0", now = 1_000)
        assertFalse(SelfUpdate.takeReopen(files, "0.3.0", now = 2_000))
        SelfUpdate.askReopen(files, "0.3.0", now = 1_000)
        assertFalse(SelfUpdate.takeReopen(files, "0.4.0", now = 1_000 + 11 * 60_000))
        assertFalse(SelfUpdate.takeReopen(files, "0.4.0"))
    }

    @Test fun theResultsAreShownOnceAfterTheUpdate() {
        val others = JSONArray().put(JSONObject().put("id", "disnans").put("ok", true).put("version", "1.1.0"))
        SelfUpdate.keepResults(files, others, "0.4.0")
        assertEquals(listOf("disnans", "pinohub"), ids(SelfUpdate.takeResults(files, "0.4.0")))
        assertEquals(0, SelfUpdate.takeResults(files, "0.4.0").length())

        // Pinohub was not replaced after all: only what did happen is told
        SelfUpdate.keepResults(files, others, "0.4.0")
        assertEquals(listOf("disnans"), ids(SelfUpdate.takeResults(files, "0.3.0")))
    }

    @Test fun nothingIsLeftWhenTheInstallFails() {
        SelfUpdate.askReopen(files, "0.3.0")
        SelfUpdate.keepResults(files, JSONArray(), "0.4.0")
        SelfUpdate.forget(files)
        assertFalse(SelfUpdate.takeReopen(files, "0.4.0"))
        assertEquals(0, SelfUpdate.takeResults(files, "0.4.0").length())
    }

    @Test fun theApksAnEarlierRunLeftAreRemoved() {
        val internal = folder.newFolder("no_backup")
        val external = folder.newFolder("external")
        val left = listOf(File(internal, "apks/disnans/a.apk"), File(external, "apks/pinohub/b.apk"))
        val kept = File(external, "adguard-settings.json")
        (left + kept).forEach {
            it.parentFile!!.mkdirs()
            it.writeText("x")
        }
        Installer.clearLeftovers(internal, external, null)
        assertTrue(left.none { it.exists() })
        assertTrue(kept.exists())
    }
}
