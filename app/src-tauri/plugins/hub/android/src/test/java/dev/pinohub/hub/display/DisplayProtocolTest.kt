package dev.pinohub.hub.display

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.DataInputStream
import java.io.IOException

class DisplayProtocolTest {
    private fun stream(vararg frames: ByteArray) = DataInputStream(ByteArrayInputStream(frames.reduce { a, b -> a + b }))

    @Test
    fun aFrameIsATypeALengthAndThePayload() {
        val bytes = DisplayProtocol.frame(DisplayProtocol.VIDEO, byteArrayOf(1, 2, 3))
        assertArrayEquals(byteArrayOf(2, 0, 0, 0, 3, 1, 2, 3), bytes)
    }

    @Test
    fun readsFramesOneByOneAndEndsAtTheEndOfTheStream() {
        val input = stream(
            DisplayProtocol.frame(DisplayProtocol.CONFIG, byteArrayOf(9)),
            DisplayProtocol.frame(DisplayProtocol.VIDEO, ByteArray(300) { 7 }),
        )
        val first = DisplayProtocol.read(input)!!
        assertEquals(DisplayProtocol.CONFIG, first.type)
        assertArrayEquals(byteArrayOf(9), first.payload)
        val second = DisplayProtocol.read(input)!!
        assertEquals(300, second.payload.size)
        assertNull(DisplayProtocol.read(input))
    }

    @Test
    fun aCutOffFrameIsTheEnd() {
        val whole = DisplayProtocol.frame(DisplayProtocol.VIDEO, ByteArray(10))
        assertNull(DisplayProtocol.read(stream(whole.copyOf(8))))
    }

    @Test(expected = IOException::class)
    fun refusesAHugeFrame() {
        DisplayProtocol.read(stream(byteArrayOf(2, 0x7f, 0, 0, 0)))
    }

    @Test
    fun helloCarriesTheVersionAndTheWayUpTheScreenIsHeld() {
        assertArrayEquals(byteArrayOf(16, 0, 0, 0, 2, 3, 0), DisplayProtocol.hello(landscape = false))
        assertArrayEquals(byteArrayOf(16, 0, 0, 0, 2, 3, 1), DisplayProtocol.hello(landscape = true))
    }

    @Test
    fun aPingIsAFrameWithoutAPayload() {
        assertArrayEquals(byteArrayOf(19, 0, 0, 0, 0), DisplayProtocol.ping())
    }

    @Test
    fun theScreenTellsItsNewWayUp() {
        assertArrayEquals(byteArrayOf(18, 0, 0, 0, 1, 1), DisplayProtocol.orientation(landscape = true))
        assertArrayEquals(byteArrayOf(18, 0, 0, 0, 1, 0), DisplayProtocol.orientation(landscape = false))
    }

    @Test
    fun touchCarriesTheActionThePointerAndThePosition() {
        val bytes = DisplayProtocol.touch(DisplayProtocol.TOUCH_MOVE, 1, 0x1234, 0xfffe)
        assertArrayEquals(byteArrayOf(17, 0, 0, 0, 6, 1, 1, 0x12, 0x34, 0xff.toByte(), 0xfe.toByte()), bytes)
    }

    @Test
    fun normalizesAPositionAndKeepsItInTheView() {
        assertEquals(0, DisplayProtocol.normalize(0f, 1000))
        assertEquals(65535, DisplayProtocol.normalize(1000f, 1000))
        assertEquals(32768, DisplayProtocol.normalize(500f, 1000))
        assertEquals(0, DisplayProtocol.normalize(-20f, 1000))
        assertEquals(65535, DisplayProtocol.normalize(1500f, 1000))
        assertEquals(0, DisplayProtocol.normalize(10f, 0))
    }

    @Test
    fun readsTheConfig() {
        val config = DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 60))!!
        assertEquals(2560, config.width)
        assertEquals(1600, config.height)
        assertEquals(60, config.fps)
        assertEquals(60, DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 0))!!.fps)
    }

    @Test
    fun aPcThatKeepsAHiddenScreenSaysSo() {
        assertFalse(DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 60))!!.keepsHidden)
        assertFalse(DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 60, 0))!!.keepsHidden)
        assertTrue(DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 60, 1))!!.keepsHidden)
    }

    @Test
    fun theScreenTellsWhetherItIsShown() {
        assertArrayEquals(byteArrayOf(20, 0, 0, 0, 1, 0), DisplayProtocol.visibility(false))
        assertArrayEquals(byteArrayOf(20, 0, 0, 0, 1, 1), DisplayProtocol.visibility(true))
    }

    @Test
    fun refusesAnotherVersionOrAShortConfig() {
        assertNull(DisplayProtocol.parseConfig(byteArrayOf(2, 0x0a, 0x00, 0x06, 0x40, 60)))
        assertNull(DisplayProtocol.parseConfig(byteArrayOf(4, 0x0a, 0x00, 0x06, 0x40, 60)))
        assertNull(DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00)))
        assertNull(DisplayProtocol.parseConfig(byteArrayOf(3, 0, 0, 0x06, 0x40, 60)))
    }

    @Test
    fun findsTheKeyFrame() {
        // AUD (9), SPS (7), PPS (8), IDR slice (5) / AUD, non-IDR slice (1)
        val key = byteArrayOf(0, 0, 0, 1, 0x09, 0x10, 0, 0, 0, 1, 0x67, 1, 0, 0, 1, 0x68, 2, 0, 0, 0, 1, 0x65, 3)
        val delta = byteArrayOf(0, 0, 0, 1, 0x09, 0x30, 0, 0, 1, 0x41, 4)
        assertEquals(listOf(9, 7, 8, 5), DisplayProtocol.nalTypes(key))
        assertTrue(DisplayProtocol.isKeyFrame(key))
        assertFalse(DisplayProtocol.isKeyFrame(delta))
        assertNotNull(DisplayProtocol.nalTypes(byteArrayOf()))
    }
}
