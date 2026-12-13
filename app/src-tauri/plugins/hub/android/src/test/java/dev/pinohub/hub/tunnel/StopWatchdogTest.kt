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
}
