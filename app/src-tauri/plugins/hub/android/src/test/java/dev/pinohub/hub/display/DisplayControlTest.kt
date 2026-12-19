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
    fun theWordsTheDeviceSaysEndWithALineBreak() {
        assertEquals("start\t75\t30\n", DisplayControl.startLine(75, 30))
        assertEquals("cancel\n", DisplayControl.CANCEL_LINE)
    }

    @Test
    fun withoutAnOfferThereIsNoLineAndNothingCanBeAsked() {
        assertFalse(DisplayControl.state().connected)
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
        assertEquals(60, DisplayChoices.fps(0))
        assertEquals(30, DisplayChoices.fps(30))
        assertEquals(60, DisplayChoices.fps(144))
    }
}
