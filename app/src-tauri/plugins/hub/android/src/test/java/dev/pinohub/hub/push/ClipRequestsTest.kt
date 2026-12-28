package dev.pinohub.hub.push

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class ClipRequestsTest {
    @Test fun sendingATextToFriends() {
        assertEquals(
            "clips?kind=text&to=bob%40github%2Ccarol%40github&name=&mime=text%2Fplain&device=dev1",
            ClipRequests.createPath("text", listOf("bob@github", " carol@github ", "bob@github", ""), "", "text/plain", "dev1"),
        )
    }

    @Test fun onlyOwnDevicesWhenNoOneIsChosen() {
        assertEquals(
            "clips?kind=file&to=&name=%E5%86%99%E7%9C%9F%201.pdf&mime=application%2Fpdf&device=d",
            ClipRequests.createPath("file", emptyList(), "写真 1.pdf", "application/pdf", "d"),
        )
    }

    @Test fun onlyTheThreeKinds() {
        assertThrows(IllegalArgumentException::class.java) { ClipRequests.createPath("link", emptyList(), "", "", "d") }
    }

    @Test fun history() {
        assertEquals("clips?limit=50", ClipRequests.listPath(null))
        assertEquals("clips?limit=50", ClipRequests.listPath(""))
        assertEquals("clips?limit=20&before=01HX", ClipRequests.listPath("01HX", 20))
    }

    @Test fun onlyServerIds() {
        assertEquals("clips/01HXABC", ClipRequests.clipPath("01HXABC"))
        assertEquals("clips/01HXABC/data", ClipRequests.clipPath("01HXABC", data = true))
        assertThrows(IllegalArgumentException::class.java) { ClipRequests.clipPath("../me") }
        assertThrows(IllegalArgumentException::class.java) { ClipRequests.clipPath("") }
    }

    @Test fun kinds() {
        assertEquals("image", ClipRequests.kindOf("image/png"))
        assertEquals("image", ClipRequests.kindOf("IMAGE/JPEG"))
        assertEquals("file", ClipRequests.kindOf("application/pdf"))
        assertEquals("file", ClipRequests.kindOf(""))
    }

    @Test fun cacheFileNames() {
        assertEquals("photo.png", ClipRequests.fileNameOf("photo.png", "01H"))
        assertEquals("passwd", ClipRequests.fileNameOf("../../etc/passwd", "01H"))
        assertEquals("a.txt", ClipRequests.fileNameOf("C:\\dir\\a.txt", "01H"))
        assertEquals("hidden", ClipRequests.fileNameOf("..hidden", "01H"))
        assertEquals("01H", ClipRequests.fileNameOf("", "01H"))
        assertEquals("01H", ClipRequests.fileNameOf("..", "01H"))
    }

    @Test fun aPictureInTheCacheHasItsExtension() {
        assertEquals("image.png", ClipRequests.fileNameOf("image.png", "01H", "image/png"))
        assertEquals("IMG.JPEG", ClipRequests.fileNameOf("IMG.JPEG", "01H", "image/jpeg"))
        assertEquals("1000012345.jpg", ClipRequests.fileNameOf("1000012345", "01H", "image/jpeg"))
        assertEquals("01H.webp", ClipRequests.fileNameOf("", "01H", "image/webp"))
        assertEquals("a.tmp.png", ClipRequests.fileNameOf("a.tmp", "01H", "IMAGE/PNG"))
        assertEquals("report", ClipRequests.fileNameOf("report", "01H", "application/pdf"))
    }
}
