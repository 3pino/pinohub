package dev.pinohub.hub.display

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class HzTallyTest {
    @Test
    fun theLineSaysHowLongAtEachHzAndOnlyAfterANewLook() {
        val tally = HzTally()
        assertNull(tally.line())
        assertEquals(1, tally.add(120))
        tally.add(60)
        assertEquals(3, tally.add(60))
        assertEquals("the screen's Hz, looked at each second: 60 Hz for 2 s, 120 Hz for 1 s", tally.line())
        assertNull(tally.line())
        tally.add(30)
        assertEquals("the screen's Hz, looked at each second: 30 Hz for 1 s, 60 Hz for 2 s, 120 Hz for 1 s", tally.line())
    }
}
