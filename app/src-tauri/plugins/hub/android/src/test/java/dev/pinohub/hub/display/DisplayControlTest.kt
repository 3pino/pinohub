package dev.pinohub.hub.display

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DisplayControlTest {
    @Test
    fun readsWhatThePcSaysOfTheUse() {
        val s = DisplayControl.parseState("state\tpreparing\t42\tffmpeg をダウンロード中 12%")!!
        assertTrue(s.connected)
        assertEquals("preparing", s.state)
        assertEquals(42, s.progress)
        assertEquals("ffmpeg をダウンロード中 12%", s.message)
        // No message is an empty one, and the bar stays between 0 and 100
        val off = DisplayControl.parseState("state\toff\t0")!!
        assertEquals("", off.message)
        assertEquals(100, DisplayControl.parseState("state\trunning\t250\tTB323FU")!!.progress)
    }

    @Test
    fun otherLinesAreNotStates() {
        assertNull(DisplayControl.parseState("ping"))
        assertNull(DisplayControl.parseState("state\toff"))
        assertNull(DisplayControl.parseState("state\toff\tmany"))
        assertNull(DisplayControl.parseState(""))
    }

    @Test
    fun readsTheAddressesThePcSaysItHas() {
        assertEquals(listOf("100.101.102.103"), DisplayControl.parseWho("who\t100.101.102.103"))
        assertEquals(
            listOf("100.1.1.1", "fd7a:115c:a1e0::1"),
            DisplayControl.parseWho("who\t100.1.1.1, fd7a:115c:a1e0::1\r"),
        )
        // What is not an address is left out; a line that says nothing is no line
        assertEquals(listOf("100.1.1.1"), DisplayControl.parseWho("who\tpc-name,100.1.1.1,a.b.c.d"))
        assertEquals(emptyList<String>(), DisplayControl.parseWho("who\tpc-name"))
        assertNull(DisplayControl.parseWho("who\t"))
        assertNull(DisplayControl.parseWho("who"))
        assertNull(DisplayControl.parseWho("state\toff\t0"))
    }

    @Test
    fun theAddressesTheDeviceSaysEndWithALineBreak() {
        assertEquals("who\t100.1.1.1,fd7a::1\n", DisplayControl.whoLine(listOf("100.1.1.1", "fd7a::1")))
    }

    @Test
    fun theWordsTheDeviceSaysEndWithALineBreak() {
        assertEquals("start\t75\t120\thz\n", DisplayControl.startLine(75, 120))
        assertEquals("cancel\n", DisplayControl.CANCEL_LINE)
    }

    @Test
    fun withoutAnOfferThereIsNoLineAndNothingCanBeAsked() {
        assertFalse(DisplayControl.state().connected)
        assertEquals(emptyList<String>(), DisplayControl.peerAddresses())
        assertEquals(DisplayControl.NOT_JOINED, DisplayControl.start(100, 60))
        assertEquals(DisplayControl.NOT_JOINED, DisplayControl.cancel())
    }

    @Test
    fun theTapOnTheOfferIsHeardOnce() {
        DisplayControl.takeOpenRequest()
        assertFalse(DisplayControl.takeOpenRequest())
        DisplayControl.requestOpen()
        assertTrue(DisplayControl.takeOpenRequest())
        assertFalse(DisplayControl.takeOpenRequest())
    }

    @Test
    fun whatIsNotOneOfTheChoicesIsTheFirstOne() {
        assertEquals(100, DisplayChoices.scale(0))
        assertEquals(75, DisplayChoices.scale(75))
        assertEquals(100, DisplayChoices.scale(60))
    }

    @Test
    fun theHzIsOnlyWhatWasChosen() {
        assertEquals(0, DisplayChoices.hz(0, 0))
        assertEquals(120, DisplayChoices.hz(120, 0))
        assertEquals(60, DisplayChoices.hz(60, 30))
        assertEquals(0, DisplayChoices.hz(144, 0))
        // The key of before: 60 was written without being chosen, 30 was chosen
        assertEquals(0, DisplayChoices.hz(0, 60))
        assertEquals(60, DisplayChoices.hz(0, 30))
    }
}
