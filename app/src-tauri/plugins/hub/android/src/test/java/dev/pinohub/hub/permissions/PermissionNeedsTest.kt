package dev.pinohub.hub.permissions

import dev.pinohub.hub.permissions.PermissionNeeds.State
import org.junit.Assert.assertEquals
import org.junit.Test

class PermissionNeedsTest {
    private val unused = State(onboarded = false, serviceWanted = false, vpn = false, copy = false, sdk = 35)
    private fun ids(state: State) = PermissionNeeds.of(state).map { it.id }

    @Test
    fun nothingBeforeTheSetupIsDone() {
        assertEquals(emptyList<String>(), ids(unused))
    }

    @Test
    fun theFeaturesInUseAddTheirSettings() {
        val set = unused.copy(onboarded = true)
        assertEquals(listOf("notifications", "all_files"), ids(set))
        assertEquals(listOf("notifications"), ids(set.copy(sdk = 29)))
        assertEquals(listOf("notifications", "battery", "all_files"), ids(set.copy(serviceWanted = true)))
        assertEquals(listOf("notifications", "battery", "all_files", "vpn"), ids(set.copy(serviceWanted = true, vpn = true)))
        assertEquals(listOf("notifications", "all_files", "overlay", "shizuku"), ids(set.copy(copy = true)))
        assertEquals(listOf("notifications", "all_files", "overlay", "shizuku"), ids(set.copy(share = true)))
        assertEquals(listOf("notifications", "all_files", "overlay", "shizuku"), ids(set.copy(copy = true, share = true)))
    }
}
