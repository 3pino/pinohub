package dev.pinohub.hub.copy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CopyRulesTest {
    private val pkg = "dev.pinohub.app"

    @Test fun theLineOfAChange() {
        // Android 10 and later, `logcat -v brief`
        val line = "E/ClipboardService( 1234): Denying clipboard access to dev.pinohub.app, application is not in focus nor is it a system service for user 0"
        assertTrue(CopyRules.isClipChange(line, pkg))
        assertTrue(CopyRules.isClipChange("Denying clipboard access to dev.pinohub.app", pkg))
    }

    @Test fun notAChangeForPinohub() {
        // Another app's listener, an app whose name only begins like Pinohub's, another line
        assertFalse(CopyRules.isClipChange("E/ClipboardService( 1234): Denying clipboard access to com.example, application is not in focus", pkg))
        assertFalse(CopyRules.isClipChange("E/ClipboardService( 1234): Denying clipboard access to dev.pinohub.app.other, application", pkg))
        assertFalse(CopyRules.isClipChange("E/ClipboardService( 1234): something else about dev.pinohub.app", pkg))
    }

    @Test fun theStartOfTheLog() {
        assertEquals("1766300000.007", CopyRules.logcatSince(1_766_300_000_007))
        assertEquals("1766300000.120", CopyRules.logcatSince(1_766_300_000_120))
    }

    @Test fun theButtonIsAtTheRightEdge() {
        assertEquals(1018 to 1575, CopyRules.place(50, 12, 1080, 2400))
        // A screen smaller than the button
        assertEquals(0 to 0, CopyRules.place(50, 12, 40, 40))
    }
}
