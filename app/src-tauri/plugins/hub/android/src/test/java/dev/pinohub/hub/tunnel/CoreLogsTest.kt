package dev.pinohub.hub.tunnel

import java.io.File
import java.nio.file.Files
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class CoreLogsTest {
    private lateinit var dir: File
    private lateinit var paths: TunnelPaths

    private val exitSelf = 1
    private val packageUpdated = 16

    @Before
    fun setUp() {
        dir = Files.createTempDirectory("tunnel").toFile()
        paths = TunnelPaths(dir)
        paths.base.mkdirs()
    }

    @After
    fun tearDown() {
        dir.deleteRecursively()
    }

    private fun run(log: String, modified: Long, running: Boolean) {
        paths.log.writeText(log)
        paths.log.setLastModified(modified)
        if (running) paths.running.writeText("1") else paths.running.delete()
    }

    private fun exit(reason: Int, time: Long) = ExitReasons.Entry(time, reason, "", 125, 0, 0)

    @Test
    fun aCleanStopMakesThePreviousRun() {
        run("clean", 1_000_000, running = false)
        CoreLogs.archive(paths, exit(exitSelf, 2_000_000))
        assertEquals("clean", paths.prevLog.readText())
        assertTrue(CoreLogs.lost(paths).isEmpty())
        assertFalse(paths.log.exists())
    }

    @Test
    fun aRunThatEndedItselfIsKept() {
        run("last words", 1_000_000, running = true)
        CoreLogs.archive(paths, exit(exitSelf, 1_001_000))
        assertEquals("last words", paths.lostLog(1).readText())
        assertFalse(paths.prevLog.exists())
        assertFalse("the marker is for the next run to set", paths.running.exists())
    }

    @Test
    fun aRunWithNoKnownExitIsKept() {
        run("unknown", 1_000_000, running = true)
        CoreLogs.archive(paths, null)
        assertEquals("unknown", paths.lostLog(1).readText())
    }

    @Test
    fun anUpdateExplainsItself() {
        run("update", 1_000_000, running = true)
        CoreLogs.archive(paths, exit(packageUpdated, 1_000_500))
        assertEquals("update", paths.prevLog.readText())
        assertTrue(CoreLogs.lost(paths).isEmpty())
    }

    @Test
    fun anOlderExplainedExitSaysNothingAboutThisRun() {
        // The newest record Android has is from before this run's last line
        run("newer than the record", 5_000_000, running = true)
        CoreLogs.archive(paths, exit(packageUpdated, 1_000_000))
        assertEquals("newer than the record", paths.lostLog(1).readText())
    }

    @Test
    fun keepsTheNewestThreeAndTheNewestComesFirst() {
        for (i in 1..5) {
            run("run $i", i * 1_000_000L, running = true)
            CoreLogs.archive(paths, exit(exitSelf, i * 1_000_000L + 100))
        }
        assertEquals(listOf("run 5", "run 4", "run 3"), CoreLogs.lost(paths).map { it.readText() })
    }

    @Test
    fun aLostLogSurvivesLaterCleanRuns() {
        run("lost", 1_000_000, running = true)
        CoreLogs.archive(paths, exit(exitSelf, 1_000_100))
        run("clean 1", 2_000_000, running = false)
        CoreLogs.archive(paths, exit(10, 2_000_100))
        run("clean 2", 3_000_000, running = false)
        CoreLogs.archive(paths, exit(10, 3_000_100))
        assertEquals(listOf("lost"), CoreLogs.lost(paths).map { it.readText() })
        assertEquals("clean 2", paths.prevLog.readText())
    }

    @Test
    fun rightAfterTheMoveThePreviousRunIsInTheFolderLeftBehind() {
        val old = TunnelPaths(File(dir, "left"))
        assertEquals(paths.prevLog, CoreLogs.previous(paths, null))
        assertEquals(old.log, CoreLogs.previous(paths, old))
        // A run of the new place was filed: that one is the previous run
        run("lost", 1_000_000, running = true)
        CoreLogs.archive(paths, null)
        assertEquals(paths.prevLog, CoreLogs.previous(paths, old))
    }

    @Test
    fun deletingTheLogsLeftBehindKeepsTheNodesState() {
        val logs = listOf(paths.log, paths.prevLog, paths.lostLog(1), paths.crashOutput, File(paths.crashReports, "1/go.log"))
        val state = File(paths.tailscaleState, "tailscaled.state")
        for (file in logs + state) {
            file.parentFile!!.mkdirs()
            file.writeText("x")
        }

        CoreLogs.delete(paths)

        assertEquals(emptyList<File>(), logs.filter { it.exists() })
        assertTrue(state.exists())
    }

    @Test
    fun nothingToFileWhenThereIsNoLog() {
        paths.running.writeText("1")
        CoreLogs.archive(paths, null)
        assertTrue(CoreLogs.lost(paths).isEmpty())
        assertFalse(paths.prevLog.exists())
        assertFalse(paths.running.exists())
    }
}
