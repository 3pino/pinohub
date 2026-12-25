package dev.pinohub.hub.copy

import dev.pinohub.hub.copy.CopyWatchGate.Action
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

private const val MINUTE = 60_000L

class CopyWatchGateTest {
    private val gate = CopyWatchGate()

    private fun update(nowMs: Long, wanted: Boolean = true, hasOverlay: Boolean = true, shizukuReady: Boolean = true) =
        gate.update(wanted, hasOverlay, shizukuReady, nowMs)

    @Test fun requiresSettingOverlayAndAnAuthorizedShizuku() {
        assertEquals(Action.NONE, update(0, wanted = false))
        assertEquals(Action.NONE, update(0, hasOverlay = false))
        assertEquals(Action.NONE, update(0, shizukuReady = false))
        assertEquals(Action.START, update(0))
        assertTrue(gate.accepting)
    }

    @Test fun closesOnBinderDeathAndWaitsForTheNextBinderWithoutOverlap() {
        assertEquals(Action.START, update(0))
        assertEquals(Action.NONE, update(0))
        assertEquals(Action.STOP, update(0, shizukuReady = false))
        assertFalse(gate.accepting)
        assertEquals(Action.NONE, update(0))
        assertFalse(gate.accepting)
        assertTrue(gate.closed(0))
        assertEquals(Action.START, update(0))
    }

    @Test fun turningOffCancelsAQueuedStartAndAnUnexpectedEndDoesNotRetryByItself() {
        assertEquals(Action.START, update(0))
        assertFalse(gate.closed(MINUTE))
        assertEquals(Action.START, update(MINUTE))
        assertEquals(Action.STOP, update(MINUTE, shizukuReady = false))
        assertEquals(Action.NONE, update(MINUTE))
        assertEquals(Action.NONE, update(MINUTE, wanted = false))
        assertFalse(gate.closed(MINUTE))
        assertFalse(gate.accepting)
    }

    @Test fun startsAgainAfterAnEndByItselfOfAWatchThatLasted() {
        assertEquals(Action.START, update(0))
        gate.closed(10 * MINUTE)
        assertEquals(0L, gate.waitMs)
        assertEquals(Action.START, update(10 * MINUTE))
    }

    @Test fun waitsLongerEachTimeWhileTheWatchKeepsEndingAtOnce() {
        var now = 0L
        for (minutes in listOf<Long>(1, 2, 4, 8, 16, 32, 60, 60)) {
            assertEquals(Action.START, update(now))
            now += 1_000
            gate.closed(now)
            assertEquals(minutes * MINUTE, gate.waitMs)
            assertEquals(Action.NONE, update(now + gate.waitMs - 1))
            now += gate.waitMs
        }
    }

    @Test fun aWatchThatLastedResetsTheWait() {
        assertEquals(Action.START, update(0))
        gate.closed(1_000)
        assertEquals(Action.START, update(1_000 + MINUTE))
        gate.closed(10 * MINUTE)
        assertEquals(0L, gate.waitMs)
    }

    @Test fun turningItOffOrLosingAConditionForgetsTheWait() {
        for (lost in listOf<(Long) -> Action>(
            { update(it, wanted = false) },
            { update(it, hasOverlay = false) },
            { update(it, shizukuReady = false) },
        )) {
            assertEquals(Action.START, update(0))
            gate.closed(1_000)
            assertEquals(Action.NONE, update(2_000))
            assertEquals(Action.NONE, lost(2_000))
            assertEquals(Action.START, update(2_000))
            assertEquals(Action.STOP, lost(3_000))
            assertFalse(gate.closed(3_000))
        }
    }

    @Test fun aStopThatWasAskedForDoesNotHoldBackTheNextStart() {
        assertEquals(Action.START, update(0))
        assertEquals(Action.STOP, update(1_000, wanted = false))
        gate.closed(1_000)
        assertEquals(0L, gate.waitMs)
        assertEquals(Action.START, update(1_000))
    }
}
