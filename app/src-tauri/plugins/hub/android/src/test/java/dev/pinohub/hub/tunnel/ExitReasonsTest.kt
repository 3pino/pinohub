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
        assertNull(ExitReasons.hint(1))
    }
}
