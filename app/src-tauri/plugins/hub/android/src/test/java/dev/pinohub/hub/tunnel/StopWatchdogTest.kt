package dev.pinohub.hub.tunnel

import java.util.concurrent.CountDownLatch
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StopWatchdogTest {
    @Test
    fun finishesInTime() {
        var done = false
        assertTrue(StopWatchdog.run(2_000) { done = true })
        assertTrue(done)
    }

    @Test
    fun aFailureIsStillFinished() {
        assertTrue(StopWatchdog.run(2_000) { error("boom") })
    }

    @Test
    fun givesUpOnAHangingCall() {
        val never = CountDownLatch(1)
        val start = System.nanoTime()
        assertFalse(StopWatchdog.run(200) { never.await() })
        val ms = (System.nanoTime() - start) / 1_000_000
        assertTrue("waited $ms ms", ms < 2_000)
        never.countDown()
    }

    @Test
    fun theDumpNamesThisThread() {
        assertTrue(StopWatchdog.threadDump().contains("\"${Thread.currentThread().name}\""))
    }

    @Test
    fun theDumpShowsABlockedThreadButOnlyCountsIdlePoolWorkers() {
        val never = CountDownLatch(1)
        val blocked = Thread({ never.await() }, "blocked-in-core").apply { isDaemon = true; start() }
        val pool = java.util.concurrent.Executors.newFixedThreadPool(2) { Thread(it, "idle-worker").apply { isDaemon = true } }
        repeat(2) { pool.execute { } }
        Thread.sleep(300)
        val dump = StopWatchdog.threadDump()
        assertTrue(dump, dump.contains("\"blocked-in-core\" WAITING"))
        assertFalse(dump, dump.contains("\"idle-worker\""))
        assertTrue(dump, dump.contains("idle threads left out"))
        never.countDown()
        pool.shutdownNow()
        blocked.join(1_000)
    }
}
