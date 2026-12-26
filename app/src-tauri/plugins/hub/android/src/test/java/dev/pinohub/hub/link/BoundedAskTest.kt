package dev.pinohub.hub.link

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

class BoundedAskTest {
    private val executor = Executors.newCachedThreadPool()

    @Test
    fun theAnswerIsAskedEachTime() {
        val times = AtomicInteger()
        val ask = BoundedAsk(5_000, 60_000, executor) { times.incrementAndGet() }
        assertEquals(1, ask.ask())
        assertEquals(2, ask.ask())
    }

    @Test
    fun aQuestionThatHangsIsNotAskedAgainMeanwhile() {
        val answer = CountDownLatch(1)
        val times = AtomicInteger()
        val ask = BoundedAsk(20, 60_000, executor) {
            times.incrementAndGet()
            answer.await()
            "up"
        }
        repeat(3) { assertNull(ask.ask()) }
        assertEquals(1, times.get())
        // It answers at last: the next question is a new one
        answer.countDown()
        var got: String? = null
        for (i in 0 until 500) {
            got = ask.ask()
            if (got != null) break
        }
        assertEquals("up", got)
    }

    @Test
    fun aQuestionNeverAnsweredIsAskedAnewLater() {
        val never = CountDownLatch(1)
        val times = AtomicInteger()
        var clock = 0L
        val ask = BoundedAsk(2_000, 30_000, executor, { clock }) {
            if (times.incrementAndGet() == 1) never.await()
            "up"
        }
        clock = 1_000
        assertNull(ask.ask())
        clock = 30_999
        assertNull(ask.ask())
        assertEquals(1, times.get())
        clock = 31_000
        assertEquals("up", ask.ask())
        never.countDown()
    }

    @Test
    fun aQuestionThatFailsGivesNothing() {
        val ask = BoundedAsk<String>(5_000, 60_000, executor) { error("the core went away") }
        assertNull(ask.ask())
    }
}
