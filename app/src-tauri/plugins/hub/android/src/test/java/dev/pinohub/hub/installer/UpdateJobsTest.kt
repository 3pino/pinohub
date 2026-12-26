package dev.pinohub.hub.installer

import dev.pinohub.hub.installer.UpdateJobs.Step
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** The return values of `update_download`, `update_install` and `update` (development/link.md, "更新を頼む"). */
class UpdateJobsTest {
    private var now = 1_000L
    private val jobs = UpdateJobs { now }
    private val pkg = "dev.offsave.app"
    private val missing = Step.Refused("not_downloaded")

    private fun apk() = File.createTempFile("held", ".apk").apply { deleteOnExit() }
    private fun state() = jobs.get(pkg)?.state

    /** `update_download` of [tag] that has finished. */
    private fun held(tag: String): File {
        assertEquals(Step.Start(), jobs.download(pkg, tag, install = false))
        val file = apk()
        assertFalse(jobs.fetched(pkg, file))
        return file
    }

    @Test fun whileItDownloads() {
        assertEquals(missing, jobs.install(pkg, "v1.1.0"))
        assertEquals(Step.Start(), jobs.download(pkg, "v1.1.0", install = false))
        assertEquals(Step.Going, jobs.download(pkg, "v1.1.0", install = false))
        assertEquals(Step.Refused("busy"), jobs.download(pkg, "v1.2.0", install = false))
        assertEquals(missing, jobs.install(pkg, "v1.1.0"))
        assertEquals(missing, jobs.install(pkg, "v1.2.0"))
        assertTrue(jobs.running())
    }

    @Test fun theHeldApkIsInstalledAndIsNotShownAsDownloadedAfterwards() {
        val file = held("v1.1.0")
        assertEquals("downloaded", state())
        assertFalse(jobs.running())
        assertEquals(Step.Going, jobs.download(pkg, "v1.1.0", install = false))
        assertEquals(missing, jobs.install(pkg, "v1.2.0"))

        assertEquals(Step.Start(file), jobs.install(pkg, "v1.1.0"))
        // At once, and not `installing` before `pm install` begins: the app saves once more when it reads that
        assertEquals("downloading", state())
        assertEquals(Step.Going, jobs.install(pkg, "v1.1.0"))
        jobs.installing(pkg)
        assertEquals("installing", state())
        assertEquals(Step.Going, jobs.install(pkg, "v1.1.0"))
        assertEquals(Step.Going, jobs.download(pkg, "v1.1.0", install = false))
        assertEquals(Step.Refused("busy"), jobs.download(pkg, "v1.2.0", install = false))
        assertEquals(missing, jobs.install(pkg, "v1.2.0"))

        jobs.failed(pkg, "install_failed")
        assertEquals(missing, jobs.install(pkg, "v1.1.0"))
        assertEquals(Step.Start(), jobs.download(pkg, "v1.1.0", install = false))
    }

    @Test fun updateDoesBothAndTakesWhatIsHeld() {
        assertEquals(Step.Start(), jobs.download(pkg, "v1.1.0", install = true))
        assertEquals(Step.Going, jobs.download(pkg, "v1.1.0", install = true))
        assertTrue(jobs.fetched(pkg, apk()))
        assertEquals("downloading", state())
        jobs.installing(pkg)
        jobs.done(pkg)
        assertEquals("done", state())

        val file = held("v1.2.0")
        assertEquals(Step.Start(file), jobs.download(pkg, "v1.2.0", install = true))
        assertEquals("downloading", state())
        jobs.done(pkg)

        // Asked while `update_download` runs: installed once it is here
        assertEquals(Step.Start(), jobs.download(pkg, "v1.3.0", install = false))
        assertEquals(Step.Going, jobs.download(pkg, "v1.3.0", install = true))
        assertTrue(jobs.fetched(pkg, apk()))
    }

    @Test fun anotherTagLetsTheHeldApkGo() {
        for (install in listOf(false, true)) {
            val old = held("v1.1.0")
            assertEquals(Step.Start(), jobs.download(pkg, "v1.2.0", install))
            assertFalse(old.exists())
            jobs.failed(pkg, "download_failed")
        }
    }

    @Test fun whatIsHeldIsLetGoAfterADayOrWhenTheAppNoLongerTakesIt() {
        val kept = held("v1.1.0")
        now += UpdateJobs.HELD_MS
        jobs.sweep { _, _ -> true }
        assertEquals("downloaded", state())
        now += 1
        jobs.sweep { _, _ -> true }
        assertNull(jobs.get(pkg))
        assertFalse(kept.exists())

        val overtaken = held("v1.1.0")
        jobs.sweep { asked, tag -> !(asked == pkg && tag == "v1.1.0") }
        assertNull(jobs.get(pkg))
        assertFalse(overtaken.exists())

        held("v1.1.0").delete()
        assertNull(jobs.get(pkg))
        assertEquals(missing, jobs.install(pkg, "v1.1.0"))
    }

    @Test fun eachAppHasItsOwn() {
        held("v1.1.0")
        assertEquals(missing, jobs.install("dev.fixplor.app", "v1.1.0"))
        assertEquals(Step.Start(), jobs.download("dev.fixplor.app", "v2.0.0", install = false))
        assertEquals("downloaded", state())
    }
}
