package dev.pinohub.hub.display

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class InputTraceTest {
    private fun seen(kind: String, tool: Int) = InputTrace.Seen(kind, tool, "NVTCapacitivePen", 0x5002, 10.4f, 20.6f, 0.5f, 0)

    @Test
    fun theFirstOfAKindIsALineAndTheCountsFollow() {
        val trace = InputTrace()
        assertNull(trace.counts())
        assertEquals(
            "input: the first stylus hover, of NVTCapacitivePen (source 0x5002) at 10,21, pressure 0.50, buttons 0",
            trace.came(seen("hover", 2)),
        )
        assertNull(trace.came(seen("hover", 2)))
        assertTrue(trace.came(seen("down", 1))!!.startsWith("input: the first finger down"))
        assertEquals("input so far: stylus hover 2, finger down 1; told the PC: nothing", trace.counts())
        assertNull(trace.counts())
        trace.told("pen down")
        assertEquals("input so far: stylus hover 2, finger down 1; told the PC: pen down 1", trace.counts())
    }

    @Test
    fun aFrameOfInputIsNamed() {
        val trace = InputTrace()
        val sample = DisplayProtocol.PenSample(1, 2)
        assertEquals("pen hover", trace.frame(DisplayProtocol.pen(DisplayProtocol.PEN_HOVER, sample)))
        assertEquals("pen down", trace.frame(DisplayProtocol.pen(DisplayProtocol.PEN_DOWN, sample)))
        assertEquals("touch up", trace.frame(DisplayProtocol.touch(DisplayProtocol.TOUCH_UP, 0, 1, 2)))
        assertNull(trace.frame(DisplayProtocol.ping()))
    }
}
