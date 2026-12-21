package dev.pinohub.hub.installer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

class InstallJobsTest {
    @Test fun differentAppsRunTogetherAndSameAppIsRefused() {
        try {
            assertTrue(InstallJobs.begin("disnans"))
            assertTrue(InstallJobs.begin("fixplor"))
            assertFalse(InstallJobs.begin("disnans"))
            assertEquals(
                mapOf("disnans" to InstallJobs.DOWNLOADING, "fixplor" to InstallJobs.DOWNLOADING),
                InstallJobs.snapshot(),
            )

            InstallJobs.setPhase("disnans", InstallJobs.INSTALLING)
            InstallJobs.setPhase("fixplor", InstallJobs.WAITING)
            assertEquals(InstallJobs.INSTALLING, InstallJobs.snapshot()["disnans"])
            assertEquals(InstallJobs.WAITING, InstallJobs.snapshot()["fixplor"])

            InstallJobs.end("disnans")
            assertEquals(mapOf("fixplor" to InstallJobs.WAITING), InstallJobs.snapshot())
            // A late update after finish must not bring the entry back
            InstallJobs.setPhase("disnans", InstallJobs.INSTALLING)
            assertFalse(InstallJobs.snapshot().containsKey("disnans"))
        } finally {
            InstallJobs.end("disnans")
            InstallJobs.end("fixplor")
        }
    }

    @Test fun installLockWaitsOnlyWhenContended() {
        val uncontendedWait = AtomicBoolean(false)
        InstallJobs.withInstallLock(onWait = { uncontendedWait.set(true) }) {}
        assertFalse(uncontendedWait.get())

        val firstHolding = CountDownLatch(1)
        val releaseFirst = CountDownLatch(1)
        val secondWaiting = CountDownLatch(1)
        val secondEntered = CountDownLatch(1)
        val secondWaited = AtomicBoolean(false)

        val first = thread {
            InstallJobs.withInstallLock {
                firstHolding.countDown()
                assertTrue(releaseFirst.await(5, TimeUnit.SECONDS))
            }
        }
        assertTrue(firstHolding.await(5, TimeUnit.SECONDS))

        val second = thread {
            InstallJobs.withInstallLock(onWait = {
                secondWaited.set(true)
                secondWaiting.countDown()
            }) {
                secondEntered.countDown()
            }
        }

        assertTrue(secondWaiting.await(5, TimeUnit.SECONDS))
        assertTrue(secondWaited.get())
        assertEquals(1, secondEntered.count)

        releaseFirst.countDown()
        assertTrue(secondEntered.await(5, TimeUnit.SECONDS))
        first.join(5000)
        second.join(5000)
    }

    @Test fun aDownloadFolderServesOneInstallAtATime() {
        val ran = InstallJobs.withDir("apks/test-a") {
            // The same folder is refused while it is in use; another folder is not
            val refused = try {
                InstallJobs.withDir("apks/test-a") { "ran" }
                null
            } catch (f: Installer.Failure) {
                f.code
            }
            assertEquals("busy", refused)
            assertEquals("other", InstallJobs.withDir("apks/test-b") { "other" })
            "first"
        }
        assertEquals("first", ran)
        // Free again once done, also after a failure inside
        val failed = try {
            InstallJobs.withDir<String>("apks/test-a") { throw Installer.Failure("download_failed", "x") }
        } catch (f: Installer.Failure) {
            f.code
        }
        assertEquals("download_failed", failed)
        assertEquals("again", InstallJobs.withDir("apks/test-a") { "again" })
    }
}
