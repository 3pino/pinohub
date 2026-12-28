package dev.pinohub.hub.push

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Pinohub Clip: which clips go straight to the clipboard (no notification), and which one stays there. */
class SyncedClipTest {
    private fun clip(from: String, kind: String) =
        Clip(id = "01", from = from, fromName = from, fromDevice = "pc", kind = kind, mime = "text/plain", name = "", size = 2, text = "hi")

    @Test
    fun aTextOrAPictureFromMyOtherDeviceIsCopied() {
        assertTrue(Messages.isSynced(clip("alice", "text"), "alice"))
        assertTrue(Messages.isSynced(clip("alice", "image"), "alice"))
    }

    @Test
    fun friendsFilesAndUnknownLoginsAreNotified() {
        assertFalse(Messages.isSynced(clip("bob", "text"), "alice"))
        assertFalse(Messages.isSynced(clip("bob", "image"), "alice"))
        assertFalse(Messages.isSynced(clip("alice", "file"), "alice"))
        assertFalse(Messages.isSynced(clip("alice", "text"), ""))
        assertFalse(Messages.isSynced(clip("alice", "image"), null))
    }

    @Test
    fun theLastClipStaysAndSoDoesALaterCopy() {
        val copies = Copies()
        val put = mutableListOf<String>()
        // Two pictures one after another, the first read after the second
        val first = copies.next()
        val second = copies.next()
        assertTrue(copies.ifLatest(second) { put.add("second") })
        assertFalse(copies.ifLatest(first) { put.add("first") })
        // The user copies something while one is read
        val third = copies.next()
        copies.next()
        assertFalse(copies.ifLatest(third) { put.add("third") })
        assertEquals(listOf("second"), put)
    }
}
