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

    @Test fun logcatFilterMatchesAndroidVersion() {
        assertEquals("ClipboardService:E", CopyRules.logcatFilter(32))
        assertEquals("ClipboardService:E", CopyRules.logcatFilter(35))
        assertEquals("E ClipboardService", CopyRules.logcatFilter(36))
        assertEquals("E ClipboardService", CopyRules.logcatFilter(37))
        assertEquals(
            listOf("logcat", "-v", "brief", "-T", "1766300000.007", "ClipboardService:E", "*:S"),
            CopyRules.logcatArgs("1766300000.007", 35).toList(),
        )
        assertEquals(
            listOf("logcat", "-v", "brief", "-T", "1766300000.007", "E ClipboardService", "*:S"),
            CopyRules.logcatArgs("1766300000.007", 36).toList(),
        )
        assertEquals(
            listOf("logcat", "-d", "-b", "main,system", "-v", "process,uid", "-t", "200"),
            CopyRules.probeArgs().toList(),
        )
    }

    @Test fun probeDetectsOtherUidLines() {
        val myUid = 10234
        assertTrue(CopyRules.hasOtherUidLog("I( 1000: 1234) ClipboardService: something", myUid))
        assertTrue(CopyRules.hasOtherUidLog("D( root:  512) init message", myUid))
        assertTrue(CopyRules.hasOtherUidLog("W(shell: 2450) shell line", myUid))
        assertTrue(CopyRules.hasOtherUidLog("I(10500: 9999) another app", myUid))
        assertFalse(CopyRules.hasOtherUidLog("I(10234: 5678) own log line", myUid))
        assertFalse(CopyRules.hasOtherUidLog("E(u0_a5: 5678) own short name", 10005))
        assertTrue(CopyRules.hasOtherUidLog("E(u0_a5: 5678) other short name", 10006))
        assertFalse(CopyRules.hasOtherUidLog("--------- beginning of system", myUid))
        assertFalse(CopyRules.hasOtherUidLog("", myUid))
    }

    @Test fun probeOutcomeMapsToWatchState() {
        assertEquals(CopyRules.WatchState.RUNNING, CopyRules.resolveProbe(exitCode = 0, sawOtherUid = true))
        assertEquals(CopyRules.WatchState.RUNNING, CopyRules.resolveProbe(exitCode = 1, sawOtherUid = true))
        assertEquals(CopyRules.WatchState.DENIED, CopyRules.resolveProbe(exitCode = 0, sawOtherUid = false))
        assertEquals(CopyRules.WatchState.STOPPED, CopyRules.resolveProbe(exitCode = 1, sawOtherUid = false))
    }

    @Test fun missingPermissionsGrantsOverlayBeforeReadLogs() {
        assertEquals(
            listOf(CopyRules.OVERLAY_ITEM, CopyRules.READ_LOGS_ITEM),
            CopyRules.missingPermissions(hasOverlay = false, hasReadLogs = false),
        )
        assertEquals(listOf(CopyRules.OVERLAY_ITEM), CopyRules.missingPermissions(hasOverlay = false, hasReadLogs = true))
        assertEquals(listOf(CopyRules.READ_LOGS_ITEM), CopyRules.missingPermissions(hasOverlay = true, hasReadLogs = false))
        assertEquals(emptyList<String>(), CopyRules.missingPermissions(hasOverlay = true, hasReadLogs = true))
    }

    @Test fun resumeStateRespectsAndroid12Vs13() {
        assertTrue(CopyRules.canStartInBackground(32))
        assertFalse(CopyRules.canStartInBackground(33))
        assertEquals(CopyRules.WatchState.OFF, CopyRules.statusOnResume(wanted = false, hasOverlay = true, hasReadLogs = true, sdk = 32))
        assertEquals(CopyRules.WatchState.NO_PERMISSION, CopyRules.statusOnResume(wanted = true, hasOverlay = false, hasReadLogs = true, sdk = 32))
        assertEquals(CopyRules.WatchState.NO_PERMISSION, CopyRules.statusOnResume(wanted = true, hasOverlay = true, hasReadLogs = false, sdk = 35))
        assertEquals(CopyRules.WatchState.STARTING, CopyRules.statusOnResume(wanted = true, hasOverlay = true, hasReadLogs = true, sdk = 32))
        assertEquals(CopyRules.WatchState.NEEDS_OPEN, CopyRules.statusOnResume(wanted = true, hasOverlay = true, hasReadLogs = true, sdk = 33))
    }

    @Test fun foregroundStartGuardsAgainstReopeningAndCooldown() {
        val state = CopyRules.WatchState.DENIED
        assertFalse(CopyRules.shouldStartFromForeground(wanted = false, hasPermissions = true, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        assertFalse(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = false, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        assertFalse(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = CopyRules.WatchState.STARTING, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        assertFalse(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = CopyRules.WatchState.RUNNING, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        assertTrue(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        assertTrue(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = CopyRules.WatchState.STOPPED, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        // Permissions restored externally while state was OFF/NO_PERMISSION
        assertTrue(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = CopyRules.WatchState.OFF, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        assertTrue(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = CopyRules.WatchState.NO_PERMISSION, sdk = 35, elapsedMs = 0, deniedAtMs = null))
        // Denial cooldown applies on Android 13+ for 60 seconds
        assertFalse(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = state, sdk = 33, elapsedMs = 59_999, deniedAtMs = 0))
        assertEquals(1L, CopyRules.denyCooldownRemainingMs(state, sdk = 33, elapsedMs = 59_999, deniedAtMs = 0))
        assertTrue(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = state, sdk = 33, elapsedMs = 60_000, deniedAtMs = 0))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(state, sdk = 33, elapsedMs = 60_000, deniedAtMs = 0))
        // Android 12 and earlier have no 60-second denial cache
        assertTrue(CopyRules.shouldStartFromForeground(wanted = true, hasPermissions = true, state = state, sdk = 32, elapsedMs = 1_000, deniedAtMs = 0))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(state, sdk = 32, elapsedMs = 1_000, deniedAtMs = 0))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(CopyRules.WatchState.RUNNING, sdk = 35, elapsedMs = 1_000, deniedAtMs = 0))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(state, sdk = 35, elapsedMs = 1_000, deniedAtMs = null))
    }
}
