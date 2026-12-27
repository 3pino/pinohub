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
    fun helloCarriesTheVersionTheWayUpTheScreenIsHeldAndThatItCanBeMeasured() {
        assertArrayEquals(byteArrayOf(16, 0, 0, 0, 3, 3, 0, 1), DisplayProtocol.hello(landscape = false))
        assertArrayEquals(byteArrayOf(16, 0, 0, 0, 3, 3, 1, 1), DisplayProtocol.hello(landscape = true))
    }

    @Test
    fun readsWhatTheMeasurementAsks() {
        val tune = DisplayProtocol.parseMeasure(byteArrayOf(1, 0x0b, 2)) as DisplayProtocol.Measure.Tune
        assertEquals(2, tune.generation)
        assertTrue(tune.measuring)
        assertFalse(tune.maxRefresh)
        assertTrue(tune.alternateUnbuffered)
        assertEquals(
            DisplayProtocol.Measure.Tap(0x8000, 0xffff),
            DisplayProtocol.parseMeasure(byteArrayOf(2, 0x80.toByte(), 0, 0xff.toByte(), 0xff.toByte())),
        )
        assertNull(DisplayProtocol.parseMeasure(byteArrayOf(2, 0)))
        assertNull(DisplayProtocol.parseMeasure(byteArrayOf(9, 0, 0)))
        assertNull(DisplayProtocol.parseMeasure(byteArrayOf()))
    }

    @Test
    fun thePongGivesTheQuestionBackWithTheDevicesTimes() {
        val bytes = DisplayProtocol.pong(byteArrayOf(0, 0, 0, 0, 0, 0, 0, 7), 8, 9)
        assertArrayEquals(byteArrayOf(23, 0, 0, 0, 24), bytes.copyOf(5))
        assertArrayEquals(byteArrayOf(0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0, 9), bytes.copyOfRange(5, 29))
    }

    @Test
    fun aMeasuredTouchCarriesItsTimesAfterThePosition() {
        val bytes = DisplayProtocol.measuredTouch(DisplayProtocol.TOUCH_DOWN, 1, 2, 3, 4, 5, 2, 1f, 0.5f, true)
        assertArrayEquals(
            byteArrayOf(17, 0, 0, 0, 28, 0, 1, 0, 2, 0, 3, 0, 0, 0, 0, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 5, 2, 0xff.toByte(), 0xff.toByte(), 0x13, 0x88.toByte(), 1),
            bytes,
        )
    }

    @Test
    fun thePicturesAreReportedWhenTheScreenHasShownThem() {
        val sent = ArrayList<ByteArray>()
        val records = PictureRecords { sent.add(it) }
        records.begin(3)
        records.fed(0, seq = 0, receivedNs = 10, queuedNs = 11)
        records.fed(16, seq = 1, receivedNs = 20, queuedNs = 21)
        records.output(0, nowNs = 1_000_000, held = 1)
        // Neither shown nor out of the decoder for long
        records.flush(nowNs = 2_000_000, all = false)
        assertEquals(0, sent.size)
        records.rendered(0, renderedNs = 9_000_000)
        records.flush(nowNs = 10_000_000, all = false)
        // type, length, [1, generation, count] and one record of 37 bytes
        assertArrayEquals(byteArrayOf(22, 0, 0, 0, 41, 1, 3, 0, 1, 0, 0, 0, 0), sent.single().copyOf(13))
        assertEquals(1, sent.single().last().toInt())
        // The rest goes with the next generation's start, with the number it was made under
        records.begin(4)
        assertEquals(3, sent.last()[6].toInt())
        assertEquals(2, sent.size)
    }

    @Test
    fun aTimeThatIsOnlyTheOneAskedForIsNotKept() {
        val sent = ArrayList<ByteArray>()
        val records = PictureRecords { sent.add(it) }
        records.begin(1)
        records.fed(0, seq = 0, receivedNs = 10, queuedNs = 11)
        records.output(0, nowNs = 5_000_123, held = 0)
        records.rendered(0, renderedNs = 5_000_000)
        records.flush(nowNs = 6_000_000, all = false)
        assertEquals(0, sent.size)
        // It goes as one that was not told of, with no time of being shown
        records.flush(nowNs = 600_000_000, all = false)
        assertArrayEquals(ByteArray(8), sent.single().copyOfRange(37, 45))
    }

    @Test
    fun theLinesSpeedIsOfWhatCameAfterTheFirstPiece() {
        val meter = BulkMeter()
        assertNull(meter.take(ByteArray(100), nowNs = 50))
        assertNull(meter.take(ByteArray(100), nowNs = 60))
        val report = meter.take(ByteArray(100).also { it[0] = 1 }, nowNs = 70)!!
        assertArrayEquals(DisplayProtocol.bulkReport(210, 50, 70), report)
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
        // The pen is a finger unless the PC says it takes a pen
        assertFalse(DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 60, 1))!!.takesPen)
        assertTrue(DisplayProtocol.parseConfig(byteArrayOf(3, 0x0a, 0x00, 0x06, 0x40, 60, 3))!!.takesPen)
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
