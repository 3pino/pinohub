package dev.pinohub.hub.permissions

import dev.pinohub.hub.permissions.PermissionNotices.Action
import dev.pinohub.hub.permissions.PermissionNotices.Decision
import org.junit.Assert.assertEquals
import org.junit.Test

class PermissionNoticesTest {
    private fun decide(missing: Set<String>, told: Set<String>, front: Boolean = false, showing: Boolean = false) =
        PermissionNotices.decide(missing, told, front, showing)

    @Test
    fun aMissingSettingIsToldOnce() {
        assertEquals(Decision(Action.POST, setOf("all_files")), decide(setOf("all_files"), emptySet()))
        assertEquals(Decision(Action.NONE, setOf("all_files")), decide(setOf("all_files"), setOf("all_files"), showing = true))
        // Swiped away: not posted again
        assertEquals(Decision(Action.NONE, setOf("all_files")), decide(setOf("all_files"), setOf("all_files")))
    }

    @Test
    fun anotherMissingSettingIsToldAgain() {
        assertEquals(
            Decision(Action.POST, setOf("all_files", "battery")),
            decide(setOf("all_files", "battery"), setOf("all_files"), showing = true),
        )
    }

    @Test
    fun nothingIsToldWhileTheAppIsInFront() {
        assertEquals(Decision(Action.NONE, emptySet<String>()), decide(setOf("all_files"), emptySet(), front = true))
        // Still to be told once the app is left
        assertEquals(Decision(Action.POST, setOf("all_files")), decide(setOf("all_files"), emptySet()))
    }

    @Test
    fun theNoticeGoesWhenNothingIsMissing() {
        assertEquals(Decision(Action.CANCEL, emptySet<String>()), decide(emptySet(), setOf("all_files"), showing = true))
        assertEquals(Decision(Action.CANCEL, emptySet<String>()), decide(emptySet(), setOf("all_files"), front = true, showing = true))
        assertEquals(Decision(Action.NONE, emptySet<String>()), decide(emptySet(), setOf("all_files")))
        // Missing again later: told again
        assertEquals(Decision(Action.POST, setOf("all_files")), decide(setOf("all_files"), emptySet()))
    }

    @Test
    fun whatIsLeftStaysWithoutSoundingAgain() {
        assertEquals(
            Decision(Action.UPDATE, setOf("battery")),
            decide(setOf("battery"), setOf("all_files", "battery"), showing = true),
        )
        // What was told is fixed, another one appears while in front: the old notice goes
        assertEquals(Decision(Action.CANCEL, emptySet<String>()), decide(setOf("vpn"), setOf("all_files"), front = true, showing = true))
    }
}
