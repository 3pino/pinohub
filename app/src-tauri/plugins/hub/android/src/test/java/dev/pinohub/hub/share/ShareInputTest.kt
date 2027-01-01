package dev.pinohub.hub.share

import dev.pinohub.hub.share.ShareInput.Device
import dev.pinohub.hub.share.ShareInput.Report
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareInputTest {
    private fun keys(device: Device, modifiers: Int, vararg usages: Int) = Report(
        device,
        (listOf(modifiers, 0) + usages.toList() + List(6 - usages.size) { 0 }).map { it.toByte() },
    )

    private fun mouse(buttons: Int, x: Int, y: Int, wheel: Int = 0, pan: Int = 0) = Report(
        Device.MOUSE,
        listOf(buttons, x and 0xFF, x shr 8 and 0xFF, y and 0xFF, y shr 8 and 0xFF, wheel, pan).map { it.toByte() },
    )

    @Test
    fun the_keyboard_follows_the_layout_of_the_source() {
        val input = ShareInput()
        assertEquals(listOf(keys(Device.KEYS_US, 0, 0x04)), input.line("key 30 1"))
        // Held keys are lifted on the keyboard which holds them before the other one types
        assertEquals(listOf(keys(Device.KEYS_US, 0)), input.line("layout jis"))
        assertEquals(listOf(keys(Device.KEYS_JIS, 0, 0x87)), input.line("key 89 1"))
        assertEquals(listOf(keys(Device.KEYS_JIS, 2, 0x87)), input.line("key 42 1"))
        assertEquals(listOf(keys(Device.KEYS_JIS, 2)), input.line("key 89 0"))
        assertEquals(listOf(keys(Device.KEYS_JIS, 0)), input.line("leave"))
    }

    @Test
    fun motions_and_wheels_keep_what_is_left_of_a_whole_number() {
        val input = ShareInput()
        assertEquals(emptyList<Report>(), input.line("move 0.6 -0.6"))
        assertEquals(listOf(mouse(0, 1, -1)), input.line("move 0.6 -0.6"))
        assertEquals(emptyList<Report>(), input.line("wheel 0 60"))
        // Down for the source is a negative notch
        assertEquals(listOf(mouse(0, 0, 0, wheel = -1)), input.line("wheel 0 60"))
        assertEquals(listOf(mouse(0, 0, 0, pan = -2)), input.line("wheel 1 -240"))
    }

    @Test
    fun a_held_button_is_a_drag_and_is_lifted_when_the_input_leaves() {
        val input = ShareInput()
        assertEquals(listOf(mouse(1, 0, 0)), input.line("btn 272 1"))
        assertTrue(input.dragging)
        assertEquals(listOf(mouse(0, 0, 0)), input.line("leave"))
        assertFalse(input.dragging)
        assertEquals(emptyList<Report>(), input.line("leave"))
    }

    @Test
    fun the_cursor_comes_in_just_inside_its_edge() {
        assertEquals(listOf(mouse(0, -32767, 0), mouse(0, 40, 0)), ShareInput().line("enter left"))
        assertEquals(listOf(mouse(0, 0, 32767), mouse(0, 0, -40)), ShareInput().line("enter bottom"))
    }

    @Test
    fun what_cannot_be_read_does_nothing() {
        val input = ShareInput()
        for (line in listOf("", "key", "key x 1", "key 999 1", "btn 100 1", "move 1", "move NaN 1", "wheel 2 120", "enter")) {
            assertEquals(line, emptyList<Report>(), input.line(line))
        }
    }
}
