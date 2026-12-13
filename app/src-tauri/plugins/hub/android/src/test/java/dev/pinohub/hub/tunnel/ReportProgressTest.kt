package dev.pinohub.hub.tunnel

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ReportProgressTest {
    @Test
    fun countsFromZeroToTheTotal() {
        ReportProgress.begin(total = 4, label = "start")
        var s = ReportProgress.state()
        assertTrue(s.running)
        assertEquals(0, ReportProgress.percent(s))
        assertEquals("start", s.label)

        ReportProgress.advance("next")
        ReportProgress.advance()
        s = ReportProgress.state()
        assertEquals(2, s.done)
        assertEquals("next", s.label)
        assertEquals(50, ReportProgress.percent(s))

        ReportProgress.end()
        s = ReportProgress.state()
        assertFalse(s.running)
        assertEquals(100, ReportProgress.percent(s))
    }

    @Test
    fun neverPassesTheTotal() {
        ReportProgress.begin(total = 2, label = "")
        repeat(5) { ReportProgress.advance() }
        val s = ReportProgress.state()
        assertEquals(2, s.done)
        assertEquals(100, ReportProgress.percent(s))
        ReportProgress.end()
    }

    @Test
    fun aNewReportStartsAgain() {
        ReportProgress.begin(total = 3, label = "a")
        ReportProgress.advance()
        ReportProgress.begin(total = 10, label = "b")
        val s = ReportProgress.state()
        assertEquals(0, s.done)
        assertEquals(10, s.total)
        ReportProgress.end()
    }

    @Test
    fun eachPathHasSixTests() {
        // The bar's total is built from this: DNS, two TCP targets, TCP over IPv6, UDP DNS, HTTPS
        assertEquals(6, NetProbe.TESTS_PER_PATH)
    }
}
