package dev.pinohub.hub.tunnel

import java.text.SimpleDateFormat
import java.util.Locale
import java.util.TimeZone
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ExitReasonsTest {
    private val fmt = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).apply { timeZone = TimeZone.getTimeZone("UTC") }

    @Test
    fun namesTheReasonsThatMatter() {
        assertTrue(ExitReasons.reasonName(3).startsWith("LOW_MEMORY"))
        assertTrue(ExitReasons.reasonName(5).startsWith("CRASH_NATIVE"))
        assertTrue(ExitReasons.reasonName(11).startsWith("USER_STOPPED"))
        assertEquals("reason 99", ExitReasons.reasonName(99))
    }

    @Test
    fun rendersOneLine() {
        val e = ExitReasons.Entry(0, 3, "lmkd", 125, 200 * 1024, 300 * 1024)
        val s = ExitReasons.render(e, fmt)
        assertTrue(s, s.startsWith("1970-01-01 00:00:00  LOW_MEMORY"))
        assertTrue(s, s.contains("\"lmkd\""))
        assertTrue(s, s.contains("pss=200MB rss=300MB"))
        assertTrue(s, s.contains("=> memory pressure"))
    }

    @Test
    fun noHintForTheUsersOwnStop() {
        assertNull(ExitReasons.hint(10))
        assertNull(ExitReasons.hint(11))
    }

    @Test
    fun showsTheExitCodeOfAProcessThatEndedItself() {
        val s = ExitReasons.render(ExitReasons.Entry(0, 1, "", 125, 0, 164 * 1024, status = 2), fmt)
        assertTrue(s, s.contains("EXIT_SELF (the app ended itself) exit code 2"))
        assertTrue(s, s.contains("=> the process called exit() itself"))
        assertTrue(s, s.contains("core crash reports"))
    }

    @Test
    fun showsTheSignalOfAKilledProcess() {
        val s = ExitReasons.render(ExitReasons.Entry(0, 2, "", 125, 0, 0, status = 9), fmt)
        assertTrue(s, s.contains("SIGNALED (killed by a signal) signal 9"))
        assertTrue(s, s.contains("stop watchdog"))
    }
}
