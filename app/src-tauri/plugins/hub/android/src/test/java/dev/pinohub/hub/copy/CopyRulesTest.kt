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

    @Test fun foregroundActionHandlesCooldownAndManualRetry() {
        val denied = CopyRules.WatchState.DENIED
        // Disabled, missing permissions, running, or actively probing
        assertEquals(CopyRules.ForegroundAction.IGNORE, CopyRules.foregroundAction(wanted = false, hasPermissions = true, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = true))
        assertEquals(CopyRules.ForegroundAction.IGNORE, CopyRules.foregroundAction(wanted = true, hasPermissions = false, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = true))
        assertEquals(CopyRules.ForegroundAction.IGNORE, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.RUNNING, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = true))
        assertEquals(CopyRules.ForegroundAction.IGNORE, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.STARTING, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = true))
        // Normal foreground start
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = false))
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.STOPPED, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = false))
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.OFF, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = false))
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.NO_PERMISSION, sdk = 35, elapsedMs = 0, deniedAtMs = null, retryPending = false, manual = false))
        // Denial cooldown on Android 13+ (60 seconds): passive return ignores, manual resume waits
        assertEquals(CopyRules.ForegroundAction.IGNORE, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = denied, sdk = 33, elapsedMs = 59_999, deniedAtMs = 0, retryPending = false, manual = false))
        assertEquals(CopyRules.ForegroundAction.WAIT_COOLDOWN, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = denied, sdk = 33, elapsedMs = 59_999, deniedAtMs = 0, retryPending = false, manual = true))
        assertEquals(1L, CopyRules.denyCooldownRemainingMs(denied, sdk = 33, elapsedMs = 59_999, deniedAtMs = 0))
        // Returning during cooldown while a manual retry is queued continues waiting; after expiry it starts now
        assertEquals(CopyRules.ForegroundAction.WAIT_COOLDOWN, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.STARTING, sdk = 33, elapsedMs = 30_000, deniedAtMs = 0, retryPending = true, manual = false))
        assertEquals(CopyRules.ForegroundAction.WAIT_COOLDOWN, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 33, elapsedMs = 30_000, deniedAtMs = 0, retryPending = true, manual = false))
        assertEquals(30_000L, CopyRules.denyCooldownRemainingMs(CopyRules.WatchState.STARTING, sdk = 33, elapsedMs = 30_000, deniedAtMs = 0, retryPending = true))
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.STARTING, sdk = 33, elapsedMs = 60_000, deniedAtMs = 0, retryPending = true, manual = false))
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = CopyRules.WatchState.NEEDS_OPEN, sdk = 33, elapsedMs = 60_000, deniedAtMs = 0, retryPending = true, manual = false))
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = denied, sdk = 33, elapsedMs = 60_000, deniedAtMs = 0, retryPending = false, manual = false))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(denied, sdk = 33, elapsedMs = 60_000, deniedAtMs = 0))
        // Android 12 and earlier have no 60-second denial cache
        assertEquals(CopyRules.ForegroundAction.START_NOW, CopyRules.foregroundAction(wanted = true, hasPermissions = true, state = denied, sdk = 32, elapsedMs = 1_000, deniedAtMs = 0, retryPending = false, manual = false))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(denied, sdk = 32, elapsedMs = 1_000, deniedAtMs = 0))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(CopyRules.WatchState.RUNNING, sdk = 35, elapsedMs = 1_000, deniedAtMs = 0))
        assertEquals(0L, CopyRules.denyCooldownRemainingMs(denied, sdk = 35, elapsedMs = 1_000, deniedAtMs = null))
    }

    @Test fun noticeKindMatchesWatchState() {
        assertEquals(CopyRules.NoticeKind.NONE, CopyRules.noticeKind(CopyRules.WatchState.OFF))
        assertEquals(CopyRules.NoticeKind.NONE, CopyRules.noticeKind(CopyRules.WatchState.STARTING))
        assertEquals(CopyRules.NoticeKind.NONE, CopyRules.noticeKind(CopyRules.WatchState.RUNNING))
        assertEquals(CopyRules.NoticeKind.STOPPED, CopyRules.noticeKind(CopyRules.WatchState.NEEDS_OPEN))
        assertEquals(CopyRules.NoticeKind.STOPPED, CopyRules.noticeKind(CopyRules.WatchState.DENIED))
        assertEquals(CopyRules.NoticeKind.STOPPED, CopyRules.noticeKind(CopyRules.WatchState.STOPPED))
        assertEquals(CopyRules.NoticeKind.NO_PERMISSION, CopyRules.noticeKind(CopyRules.WatchState.NO_PERMISSION))
    }

    @Test fun ownCopyWindowSuppressesImmediateEvents() {
        assertFalse(CopyRules.isWithinOwnCopy(elapsedMs = 1_000, ownAtMs = null))
        assertTrue(CopyRules.isWithinOwnCopy(elapsedMs = 3_999, ownAtMs = 1_000))
        assertFalse(CopyRules.isWithinOwnCopy(elapsedMs = 4_000, ownAtMs = 1_000))
    }

    @Test fun clipSignatureMatchesPriorityAndHashesText() {
        val textSig = CopyRules.clipSignature("hello", "content://example/1")
        assertTrue(textSig!!.startsWith("text:"))
        assertFalse(textSig.contains("hello"))
        assertEquals(CopyRules.textSignature("hello"), textSig)
        assertEquals("uri:content://example/1", CopyRules.clipSignature("   ", "content://example/1"))
        assertEquals("uri:content://example/1", CopyRules.clipSignature(null, "content://example/1"))
        assertEquals(null, CopyRules.clipSignature("   ", null))
        assertEquals(null, CopyRules.clipSignature(null, ""))
    }

    @Test fun autoSendSkipsSensitiveEmptyDuplicateAndInFlight() {
        val sigA = CopyRules.textSignature("alpha")
        val sigB = CopyRules.textSignature("beta")
        assertTrue(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = null, inFlightSignature = null))
        assertTrue(CopyRules.shouldSendClip(sigB, isSensitive = false, lastSignature = sigA, inFlightSignature = null))
        // After copying B, copying A again is allowed
        assertTrue(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = sigB, inFlightSignature = null))
        // Sensitive clips are never auto-sent
        assertFalse(CopyRules.shouldSendClip(sigA, isSensitive = true, lastSignature = null, inFlightSignature = null))
        // Empty clips are skipped
        assertFalse(CopyRules.shouldSendClip(null, isSensitive = false, lastSignature = null, inFlightSignature = null))
        // Echoed or duplicate content is skipped
        assertFalse(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = sigA, inFlightSignature = null))
        // Already in-flight content is skipped
        assertFalse(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = sigB, inFlightSignature = sigA))
    }
}
