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
        val mark = CopyRules.logcatMark(10_187)
        assertEquals("PinohubCopyWatch10187:S", mark)
        assertEquals(
            listOf("logcat", "-v", "brief", "-T", "1766300000.007", "ClipboardService:E", mark, "*:S"),
            CopyRules.logcatArgs("1766300000.007", 35, mark).toList(),
        )
        assertEquals(
            listOf("logcat", "-v", "brief", "-T", "1766300000.007", "E ClipboardService", mark, "*:S"),
            CopyRules.logcatArgs("1766300000.007", 36, mark).toList(),
        )
    }

    @Test fun whatPinohubPutThereIsKnownByItsAddress() {
        val pkg = "dev.pinohub.app"
        assertTrue(CopyRules.isOwnAddress("content://dev.pinohub.app.fileprovider/my_cache_images/clip-copy/01H/image.png", pkg))
        assertFalse(CopyRules.isOwnAddress("content://media/external/images/media/1", pkg))
        assertFalse(CopyRules.isOwnAddress("content://dev.pinohub.app.fileprovider.other/x", pkg))
        assertFalse(CopyRules.isOwnAddress(null, pkg))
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
        assertEquals(null, CopyRules.clipSignature("   ", null))
        assertEquals(null, CopyRules.clipSignature(null, ""))
    }

    @Test fun onlyFileAddressesAreOpenedAsFiles() {
        assertTrue(CopyRules.isFileAddress("content"))
        assertTrue(CopyRules.isFileAddress("file"))
        assertTrue(CopyRules.isFileAddress("android.resource"))
        assertFalse(CopyRules.isFileAddress("https"))
        assertFalse(CopyRules.isFileAddress("geo"))
        assertFalse(CopyRules.isFileAddress(null))
    }

    @Test fun theLogSaysWhyWithoutTheContent() {
        assertEquals("marked sensitive", CopyRules.skipReason("text:a", isSensitive = true))
        assertEquals("empty", CopyRules.skipReason(null, isSensitive = false))
        assertEquals("same as the last clip sent or received", CopyRules.skipReason("text:a", isSensitive = false))
        val secret = java.io.FileNotFoundException("content://com.example/secret.pdf")
        assertEquals("file or network error (FileNotFoundException)", CopyRules.failureReason(secret, isFile = true, offline = false))
        assertEquals("not connected to the server", CopyRules.failureReason(secret, isFile = true, offline = true))
        assertEquals(
            "SocketTimeoutException: timeout",
            CopyRules.failureReason(java.net.SocketTimeoutException("timeout"), isFile = false, offline = false),
        )
        // org.json quotes what it read: the server's answer holds the text that was sent
        val quoted = org.json.JSONException("Unterminated object at {\"text\":\"the copied text")
        assertEquals("file or network error (JSONException)", CopyRules.failureReason(quoted, isFile = false, offline = false))
    }

    @Test fun autoSendSkipsSensitiveEmptyDuplicateAndInFlight() {
        val sigA = CopyRules.clipSignature("alpha", null)
        val sigB = CopyRules.clipSignature("beta", null)
        assertTrue(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = null, inFlightSignature = null))
        assertTrue(CopyRules.shouldSendClip(sigB, isSensitive = false, lastSignature = sigA, inFlightSignature = null))
        // After copying B, copying A again is allowed
        assertTrue(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = sigB, inFlightSignature = null))
        assertFalse(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = sigA, inFlightSignature = null))
        // Sensitive clips are never auto-sent
        assertFalse(CopyRules.shouldSendClip(sigA, isSensitive = true, lastSignature = null, inFlightSignature = null))
        // Empty clips are skipped
        assertFalse(CopyRules.shouldSendClip(null, isSensitive = false, lastSignature = null, inFlightSignature = null))
        // Already in-flight content is skipped
        assertFalse(CopyRules.shouldSendClip(sigA, isSensitive = false, lastSignature = null, inFlightSignature = sigA))
    }
}
