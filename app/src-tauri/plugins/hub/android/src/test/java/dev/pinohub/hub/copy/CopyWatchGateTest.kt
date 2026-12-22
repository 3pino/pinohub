package dev.pinohub.hub.copy

import dev.pinohub.hub.copy.CopyWatchGate.Action
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CopyWatchGateTest {
    @Test fun requiresSettingOverlayAndAnAuthorizedShizuku() {
        val gate = CopyWatchGate()
        assertEquals(Action.NONE, gate.update(wanted = false, hasOverlay = true, shizukuReady = true))
        assertEquals(Action.NONE, gate.update(wanted = true, hasOverlay = false, shizukuReady = true))
        assertEquals(Action.NONE, gate.update(wanted = true, hasOverlay = true, shizukuReady = false))
        assertEquals(Action.START, gate.update(wanted = true, hasOverlay = true, shizukuReady = true))
        assertTrue(gate.accepting)
    }

    @Test fun closesOnBinderDeathAndWaitsForTheNextBinderWithoutOverlap() {
        val gate = CopyWatchGate()
        assertEquals(Action.START, gate.update(true, true, true))
        assertEquals(Action.NONE, gate.update(true, true, true))
        assertEquals(Action.STOP, gate.update(true, true, false))
        assertFalse(gate.accepting)
        assertEquals(Action.NONE, gate.update(true, true, true))
        assertFalse(gate.accepting)
        assertTrue(gate.closed())
        assertEquals(Action.START, gate.update(true, true, true))
    }

    @Test fun turningOffCancelsAQueuedStartAndUnexpectedEndDoesNotRetry() {
        val gate = CopyWatchGate()
        assertEquals(Action.START, gate.update(true, true, true))
        assertFalse(gate.closed())
        assertEquals(Action.START, gate.update(true, true, true))
        assertEquals(Action.STOP, gate.update(true, true, false))
        assertEquals(Action.NONE, gate.update(true, true, true))
        assertEquals(Action.NONE, gate.update(false, true, true))
        assertFalse(gate.closed())
        assertFalse(gate.accepting)
    }
}
