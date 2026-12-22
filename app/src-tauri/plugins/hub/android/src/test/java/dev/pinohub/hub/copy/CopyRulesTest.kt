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

    @Test fun boundsRespectInsetsAndTinyScreens() {
        val b = CopyRules.bounds(width = 1080, height = 2400, size = 100, insetLeft = 0, insetTop = 80, insetRight = 0, insetBottom = 60)
        assertEquals(CopyRules.Bounds(0, 80, 980, 2240), b)
        // Insets larger than remaining room fall back to the raw screen bounds
        assertEquals(CopyRules.Bounds(0, 0, 20, 20), CopyRules.bounds(120, 120, 100, insetLeft = 40, insetTop = 40, insetRight = 40, insetBottom = 40))
        // Screen smaller than the button
        assertEquals(CopyRules.Bounds(0, 0, 0, 0), CopyRules.bounds(40, 40, 100, insetTop = 10, insetBottom = 10))
    }

    @Test fun savedPositionStaysInBoundsAcrossRotationsAndSizes() {
        val portrait = CopyRules.bounds(1080, 2400, 144, insetTop = 90, insetBottom = 60)
        val landscape = CopyRules.bounds(2400, 1080, 144, insetLeft = 90, insetTop = 72, insetBottom = 48)
        val small = CopyRules.bounds(720, 1280, 144, insetTop = 48, insetBottom = 32)

        // Bottom-right corner stays pinned to the bottom-right on rotation and resize
        val savedCorner = CopyRules.toPosition(portrait.maxX, portrait.maxY, portrait)
        assertEquals(1f, savedCorner.x, 0.0001f)
        assertEquals(1f, savedCorner.y, 0.0001f)
        assertEquals(landscape.maxX to landscape.maxY, CopyRules.place(144, 36, 2400, 1080, savedCorner, landscape))
        assertEquals(small.maxX to small.maxY, CopyRules.place(144, 36, 720, 1280, savedCorner, small))

        // Mid-screen position scales proportionally and never leaves the bounds
        val center = CopyRules.Position(0.5f, 0.5f)
        val (lx, ly) = CopyRules.place(144, 36, 2400, 1080, center, landscape)
        assertTrue(lx in landscape.minX..landscape.maxX && ly in landscape.minY..landscape.maxY)
        assertEquals((landscape.minX + landscape.maxX) / 2, lx)
        assertEquals((landscape.minY + landscape.maxY) / 2, ly)

        // Out-of-range values clamp to edges; non-finite values fall back to default
        assertEquals(portrait.minX to portrait.maxY, CopyRules.place(144, 36, 1080, 2400, CopyRules.Position(-2f, 3f), portrait))
        assertEquals(CopyRules.place(144, 36, 1080, 2400, null, portrait), CopyRules.place(144, 36, 1080, 2400, CopyRules.Position(Float.NaN, 0.5f), portrait))
    }

    @Test fun toPositionKeepsPreviousWhenAxisHasNoRoom() {
        val prev = CopyRules.Position(0.75f, 0.25f)
        val tight = CopyRules.bounds(100, 500, 100)
        val saved = CopyRules.toPosition(0, 200, tight, prev)
        assertEquals(0.75f, saved.x, 0.0001f)
        assertEquals(0.5f, saved.y, 0.0001f)
    }

    @Test fun tapVsDragUsesTouchSlop() {
        assertFalse(CopyRules.isDrag(0f, 0f, 24))
        assertFalse(CopyRules.isDrag(24f, 0f, 24))
        assertFalse(CopyRules.isDrag(16f, 16f, 24))
        assertTrue(CopyRules.isDrag(25f, 0f, 24))
        assertTrue(CopyRules.isDrag(18f, 18f, 24))
        assertTrue(CopyRules.isDrag(-25f, 0f, 24))
    }
}
