package dev.pinohub.hub.push

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Pinohub Clip: which clips go straight to the clipboard (no notification). */
class SyncedTextTest {
    private fun clip(from: String, kind: String) =
        Clip(id = "01", from = from, fromName = from, fromDevice = "pc", kind = kind, mime = "text/plain", name = "", size = 2, text = "hi")

    @Test
    fun aTextFromMyOtherDeviceIsCopied() {
        assertTrue(Messages.isSyncedText(clip("alice", "text"), "alice"))
    }

    @Test
    fun friendsFilesAndUnknownLoginsAreNotified() {
        assertFalse(Messages.isSyncedText(clip("bob", "text"), "alice"))
        assertFalse(Messages.isSyncedText(clip("alice", "file"), "alice"))
        assertFalse(Messages.isSyncedText(clip("alice", "text"), ""))
        assertFalse(Messages.isSyncedText(clip("alice", "text"), null))
    }
}
