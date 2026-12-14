package dev.pinohub.hub.push

import org.junit.Assert.assertEquals
import org.junit.Test

class ShareNamesTest {
    @Test fun keepsTheName() {
        assertEquals("写真.jpg", ShareNames.safe("写真.jpg", 0))
    }

    @Test fun noFolders() {
        assertEquals("a.txt", ShareNames.safe("../../a.txt", 0))
        assertEquals("b.txt", ShareNames.safe("C:\\x\\b.txt", 0))
    }

    @Test fun aNameWhenThereIsNone() {
        assertEquals("file-1", ShareNames.safe("", 0))
        assertEquals("file-3", ShareNames.safe(" .. ", 2))
    }

    @Test fun pendingRoundTrip() {
        val p = ShareRequest.Pending("hi", listOf(ShareRequest.Item("/c/0", "a.pdf", "application/pdf", 12)))
        assertEquals(p, ShareRequest.Pending.of(p.toJson()))
        val noText = ShareRequest.Pending(null, emptyList())
        assertEquals(noText, ShareRequest.Pending.of(noText.toJson()))
    }
}
