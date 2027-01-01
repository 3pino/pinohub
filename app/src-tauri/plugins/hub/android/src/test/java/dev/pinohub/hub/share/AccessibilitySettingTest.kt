package dev.pinohub.hub.share

import org.junit.Assert.assertEquals
import org.junit.Test

class AccessibilitySettingTest {
    private val ours = "dev.pinohub.app/dev.pinohub.hub.share.EdgeService"
    private val other = "com.example/.Reader"

    @Test
    fun only_our_own_entry_is_added_and_removed() {
        assertEquals(ours, AccessibilitySetting.added("null", ours))
        assertEquals("$other:$ours", AccessibilitySetting.added(other, ours))
        assertEquals("$other:$ours", AccessibilitySetting.added("$ours:$other:$ours", ours))
        assertEquals(other, AccessibilitySetting.removed("$other:$ours", ours))
        assertEquals("", AccessibilitySetting.removed(ours, ours))
        assertEquals("", AccessibilitySetting.removed("null", ours))
    }

    @Test
    fun a_short_class_name_is_the_same_entry() {
        assertEquals("", AccessibilitySetting.removed(other, "com.example/com.example.Reader"))
    }
}
