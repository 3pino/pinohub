package dev.pinohub.hub.tunnel

import dev.pinohub.hub.tunnel.Recovery.Action
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class RecoveryTest {
    private class FakeStore(
        override var attempts: Int = 0,
        override var lastRunAt: Long = 0,
        override var lastRun: String = "",
        override var lastStartAt: Long = 0,
    ) : Recovery.Store

    private class Calls {
        var started = 0
        var cancelled = 0
    }

    private fun tick(
        store: FakeStore,
        want: Boolean = true,
        state: CoreState = CoreState.Stopped,
        error: String = "",
        calls: Calls = Calls(),
        now: Long = 1_000,
        refuse: Boolean = false,
    ): Pair<Action, Calls> {
        val action = Recovery.tick(
            wantRunning = want,
            state = state,
            lastError = error,
            store = store,
            now = now,
            start = { calls.started++; if (refuse) throw IllegalStateException("not allowed") },
            cancel = { calls.cancelled++ },
        )
        return action to calls
    }

    @Test
    fun startsAStoppedCoreThatIsWanted() {
        val store = FakeStore()
        val (action, calls) = tick(store)
        assertEquals(Action.START, action)
        assertEquals(1, calls.started)
        assertEquals(1, store.attempts)
        assertEquals(1_000, store.lastStartAt)
    }

    @Test
    fun leavesARunningCoreAloneAndForgetsTheTries() {
        val store = FakeStore(attempts = 2)
        val (action, calls) = tick(store, state = CoreState.Running)
        assertEquals(Action.NOTHING, action)
        assertEquals(0, calls.started)
        assertEquals(0, store.attempts)
        assertEquals("core running", store.lastRun)
    }

    @Test
    fun doesNotTouchACoreThatIsStartingOrStopping() {
        for (s in listOf(CoreState.Starting, CoreState.Stopping)) {
            val store = FakeStore(attempts = 1)
            val (action, calls) = tick(store, state = s)
            assertEquals(Action.NOTHING, action)
            assertEquals(0, calls.started)
            assertEquals("tries are kept while it is not running", 1, store.attempts)
        }
    }

    @Test
    fun doesNothingForACoreTheUserStoppedAndEndsTheJob() {
        val store = FakeStore()
        val (action, calls) = tick(store, want = false)
        assertEquals(Action.CANCEL_JOB, action)
        assertEquals(0, calls.started)
        assertEquals(1, calls.cancelled)
    }

    @Test
    fun doesNotStartAgainAfterAFailureThisProcessSaw() {
        val store = FakeStore()
        val (action, calls) = tick(store, error = "VPN の許可がありません")
        assertEquals(Action.NOTHING, action)
        assertEquals(0, calls.started)
        assertTrue(store.lastRun, store.lastRun.contains("not started again"))
    }

    @Test
    fun givesUpAfterThreeStartsThatNeverReachedRunning() {
        val store = FakeStore()
        repeat(Recovery.MAX_ATTEMPTS) { assertEquals(Action.START, tick(store).first) }
        val (action, calls) = tick(store)
        assertEquals(Action.GIVE_UP, action)
        assertEquals(0, calls.started)
        assertTrue(store.lastRun, store.lastRun.startsWith("gave up"))
    }

    @Test
    fun aRunningCoreInBetweenStartsTheCountOver() {
        val store = FakeStore()
        repeat(Recovery.MAX_ATTEMPTS) { tick(store) }
        tick(store, state = CoreState.Running)
        assertEquals(Action.START, tick(store).first)
    }

    @Test
    fun aRefusedStartIsRecordedNotThrown() {
        val store = FakeStore()
        val (action, calls) = tick(store, refuse = true)
        assertEquals(Action.START, action)
        assertEquals(1, calls.started)
        assertTrue(store.lastRun, store.lastRun.contains("refused"))
        assertEquals("a refused start still counts", 1, store.attempts)
    }

    @Test
    fun everyRunNotesItsTime() {
        val store = FakeStore()
        tick(store, state = CoreState.Running, now = 42)
        assertEquals(42, store.lastRunAt)
    }
}
