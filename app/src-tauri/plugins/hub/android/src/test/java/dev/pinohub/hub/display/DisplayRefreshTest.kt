package dev.pinohub.hub.display

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DisplayRefreshTest {
    private fun chosen(wanted: Int, vararg rates: Float): Float? =
        rates.getOrNull(DisplayRefresh.choose(rates.toList(), wanted))

    @Test
    fun theScreenIsAskedForTheHzOfTheUseOrTheNearestItHas() {
        assertEquals(120f, chosen(120, 120f, 165f, 144f, 90f, 60f, 30f))
        assertEquals(60f, chosen(60, 120f, 165f, 144f, 90f, 60f, 30f))
        // A rate that is named 120 and is a little off it
        assertEquals(119.88f, chosen(120, 60f, 119.88f, 144f))
        // None at 120: the nearest, and the faster of two as near
        assertEquals(144f, chosen(120, 60f, 165f, 144f))
        assertEquals(90f, chosen(120, 60f, 90f, 30f))
        assertEquals(150f, chosen(120, 90f, 150f))
        assertEquals(90f, chosen(60, 90f, 120f))
        assertEquals(-1, DisplayRefresh.choose(emptyList(), 60))
    }

    @Test
    fun theMeasurementComparesTheFastest() {
        assertEquals(1, DisplayRefresh.fastest(listOf(120f, 165f, 60f)))
        assertEquals(-1, DisplayRefresh.fastest(emptyList()))
    }

    @Test
    fun aScreenShows120HzOrNot() {
        assertTrue(DisplayRefresh.shows(listOf(60f, 119.88f), 120))
        assertFalse(DisplayRefresh.shows(listOf(60f, 90f), 120))
    }
}
