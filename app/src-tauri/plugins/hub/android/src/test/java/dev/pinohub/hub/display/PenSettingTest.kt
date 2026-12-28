package dev.pinohub.hub.display

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PenSettingTest {
    private fun off(listed: Boolean = true, everywhere: Boolean = false, mode: Float = 120f) =
        PenSetting.State(listed, everywhere, mode).penOff

    @Test
    fun theListCutsThePen() {
        assertTrue(off())
        assertTrue(off(mode = 144f))
        assertTrue(off(mode = 0f))
    }

    @Test
    fun thePenStaysOutOfTheListInTheStandardKindOrEverywhere() {
        assertFalse(off(listed = false))
        assertFalse(off(mode = 60f))
        assertFalse(off(everywhere = true))
    }
}
