package dev.pinohub.hub.display

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class PenAndFingersTest {
    private val sent = ArrayList<ByteArray>()
    private val pens = PenAndFingers { sent.add(it) }

    private fun at(x: Int) = DisplayProtocol.PenSample(x, 7, pressure = 0.5f)

    /** What was sent since the last look: "T" or "P", the action and x. */
    private fun told(): List<String> {
        val out = sent.map { frame ->
            val type = frame[0].toInt()
            val payload = frame.copyOfRange(5, frame.size)
            val xAt = if (type == DisplayProtocol.PEN) 3 else 2
            val x = ((payload[xAt].toInt() and 0xff) shl 8) or (payload[xAt + 1].toInt() and 0xff)
            "${if (type == DisplayProtocol.PEN) "P" else "T"} ${payload[0]} $x"
        }
        sent.clear()
        return out
    }

    private val down = DisplayProtocol.TOUCH_DOWN
    private val move = DisplayProtocol.TOUCH_MOVE
    private val up = DisplayProtocol.TOUCH_UP

    @Test
    fun aPenIsElevenBytes() {
        val sample = DisplayProtocol.PenSample(0x1234, 0x5678, pressure = 1f, eraser = true, button2 = true)
        assertArrayEquals(
            byteArrayOf(27, 0, 0, 0, 11, 0, 1, 2, 0x12, 0x34, 0x56, 0x78, -1, -1, 0, 0),
            DisplayProtocol.pen(DisplayProtocol.PEN_DOWN, sample),
        )
        // Only a pen that is on the screen presses
        val hover = DisplayProtocol.pen(DisplayProtocol.PEN_HOVER, sample.copy(eraser = false, button = true))
        assertEquals(listOf<Byte>(4, 0, 3), hover.copyOfRange(5, 8).toList())
        assertEquals(listOf<Byte>(0, 0), hover.copyOfRange(12, 14).toList())
    }

    @Test
    fun aPenLeansAwayFromWhereItsTipPoints() {
        val half = (Math.PI / 4).toFloat()
        val quarter = (Math.PI / 2).toFloat()
        // Upright
        assertEquals(0 to 0, DisplayProtocol.tilts(0f, half))
        // The tip up the screen: the pen leans to the user
        assertEquals(0 to 45, DisplayProtocol.tilts(half, 0f))
        // The tip to the right: it leans to the left
        assertEquals(-45 to 0, DisplayProtocol.tilts(half, quarter))
        assertEquals(45 to 0, DisplayProtocol.tilts(half, -quarter))
        assertEquals(0 to -45, DisplayProtocol.tilts(half, (Math.PI).toFloat()))
        // Held in the right hand: the tip up and left, the pen to the right and to the user
        val (x, y) = DisplayProtocol.tilts(half, -half)
        assertTrue(x > 0 && x == y)
        // Flat on the screen
        assertEquals(0 to 89, DisplayProtocol.tilts(quarter, 0f))
        assertEquals(0 to -89, DisplayProtocol.tilts(quarter, Math.PI.toFloat()))
    }

    @Test
    fun fingersGoAsTheyDidWhileThereIsNoPen() {
        pens.start()
        pens.finger(down, 0, 1, 1)
        pens.finger(down, 1, 2, 2)
        pens.finger(move, 0, 3, 3)
        pens.finger(up, 0, 3, 3)
        pens.finger(up, 1, 2, 2)
        assertEquals(listOf("T 0 1", "T 0 2", "T 1 3", "T 2 3", "T 2 2"), told())
    }

    @Test
    fun aStrokeHoversComesDownAndGoesAway() {
        pens.hover(at(1))
        pens.penDown(at(2))
        pens.penMove(at(3))
        pens.penUp(at(4), canceled = false)
        pens.gone()
        // Gone already
        pens.gone()
        assertEquals(listOf("P 4 1", "P 0 2", "P 1 3", "P 2 4", "P 5 4"), told())
    }

    @Test
    fun aHandThatRestsWhileThePenIsNearIsNotAFinger() {
        pens.hover(at(1))
        pens.finger(down, 0, 10, 10)
        pens.finger(move, 0, 11, 11)
        assertEquals(listOf("P 4 1"), told())
        pens.gone()
        // It came down while the pen was near: it stays no finger
        pens.finger(move, 0, 12, 12)
        pens.finger(up, 0, 12, 12)
        // The next one is a finger again
        pens.finger(down, 1, 20, 20)
        assertEquals(listOf("P 5 1", "T 0 20"), told())
    }

    @Test
    fun theFingersThatAreDownAreTakenBackWhenThePenComesDown() {
        pens.finger(down, 0, 10, 10)
        pens.finger(move, 0, 11, 11)
        pens.penDown(at(5))
        pens.finger(move, 0, 12, 12)
        pens.finger(up, 0, 12, 12)
        assertEquals(listOf("T 0 10", "T 1 11", "T 3 11", "P 0 5"), told())
    }

    @Test
    fun whileTheHandStaysNothingThatComesDownIsAFinger() {
        pens.finger(down, 0, 10, 10)
        pens.penDown(at(5))
        pens.penUp(at(5), canceled = false)
        // No hover comes while the hand is down
        pens.gone()
        pens.finger(down, 1, 20, 20)
        pens.finger(up, 0, 10, 10)
        // The second part of the hand is still there
        pens.finger(down, 2, 30, 30)
        pens.finger(up, 1, 20, 20)
        pens.finger(up, 2, 30, 30)
        pens.finger(down, 3, 40, 40)
        assertEquals(listOf("T 0 10", "T 3 10", "P 0 5", "P 2 5", "P 5 5", "T 0 40"), told())
        // A gesture that starts has nothing of an old hand, whatever was lost
        pens.penDown(at(6))
        pens.penUp(at(6), canceled = false)
        pens.gone()
        pens.start()
        pens.finger(down, 4, 50, 50)
        assertEquals(listOf("T 3 40", "P 0 6", "P 2 6", "P 5 6", "T 0 50"), told())
    }

    @Test
    fun aCancelTakesTheContactsBackAndLeavesAHoverAlone() {
        pens.hover(at(1))
        pens.cancel()
        assertEquals(listOf("P 4 1"), told())
        pens.penDown(at(2))
        pens.cancel()
        // The rest of the stroke is nothing
        pens.penMove(at(3))
        pens.penUp(at(3), canceled = false)
        assertEquals(listOf("P 0 2", "P 3 2"), told())
        // Taken back by its own lifting
        pens.penDown(at(4))
        pens.penUp(at(4), canceled = true)
        pens.gone()
        assertEquals(listOf("P 0 4", "P 3 4"), told())
    }

    @Test
    fun aResetLeavesNothingBehind() {
        pens.finger(down, 0, 10, 10)
        pens.reset()
        pens.penDown(at(2))
        pens.reset()
        assertEquals(listOf("T 0 10", "T 3 10", "P 0 2", "P 3 2"), told())
        pens.hover(at(3))
        pens.reset()
        pens.reset()
        assertEquals(listOf("P 4 3", "P 5 3"), told())
    }
}
