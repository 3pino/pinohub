package dev.pinohub.hub.display

import org.junit.Assert.assertEquals
import org.junit.Test

class DisplayRefreshTest {
    private fun chosen(vararg rates: Float): Float? = rates.getOrNull(DisplayRefresh.choose(rates.toList()))

    @Test
    fun theExtraScreenIsShownAt120HzOrTheNearestTheScreenHas() {
        assertEquals(120f, chosen(120f, 165f, 144f, 90f, 60f, 30f))
        // A rate that is named 120 and is a little off it
        assertEquals(119.88f, chosen(60f, 119.88f, 144f))
        // None at 120: the slowest above it, not the fastest
        assertEquals(144f, chosen(60f, 165f, 144f))
        // None reaches it: the fastest
        assertEquals(90f, chosen(60f, 90f, 30f))
        assertEquals(60f, chosen(60f))
        assertEquals(-1, DisplayRefresh.choose(emptyList()))
    }

    @Test
    fun theMeasurementComparesTheFastest() {
        assertEquals(1, DisplayRefresh.fastest(listOf(120f, 165f, 60f)))
        assertEquals(-1, DisplayRefresh.fastest(emptyList()))
    }
}
