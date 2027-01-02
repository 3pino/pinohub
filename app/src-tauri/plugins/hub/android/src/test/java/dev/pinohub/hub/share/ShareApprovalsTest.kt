package dev.pinohub.hub.share

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ShareApprovalsTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun file() = File(folder.root, "share.json")

    @Test
    fun approvals_stay_and_grow_by_the_nodes_of_one_certificate() {
        val approvals = ShareApprovals(file())
        approvals.approve("cert", "a1", "n1", "pc", "d1")
        approvals.approve("cert", "a1", "n2", "pc-os", "d1")
        val again = ShareApprovals(file())
        assertEquals(setOf("n1", "n2"), again.nodes())
        assertEquals("pc", again.of("cert")?.name)
    }

    @Test
    fun a_revoked_addition_stays_quiet_and_a_new_one_asks() {
        val approvals = ShareApprovals(file())
        approvals.approve("cert", "a1", "n1", "pc", "d1")
        assertEquals("pc", approvals.revoke("cert")?.name)
        assertNull(approvals.of("cert"))
        assertTrue(ShareApprovals(file()).isRefused("cert", "a1"))
        assertFalse(approvals.isRefused("cert", "a2"))
    }

    @Test
    fun a_revoked_source_is_let_in_until_it_heard_it() {
        val approvals = ShareApprovals(file())
        approvals.approve("cert", "a1", "n1", "pc", "d1")
        approvals.revoke("cert")
        // Also after a restart: the PC may be off until later
        assertEquals(setOf("n1"), ShareApprovals(file()).nodes())
        assertTrue(approvals.all().isEmpty())
        approvals.told("cert")
        assertTrue(approvals.nodes().isEmpty())
        assertTrue(ShareApprovals(file()).nodes().isEmpty())
        assertTrue(ShareApprovals(file()).isRefused("cert", "a1"))
    }

    @Test
    fun a_revoked_source_which_removes_itself_is_not_let_in_any_more() {
        val approvals = ShareApprovals(file())
        approvals.approve("cert", "a1", "n1", "pc", "d1")
        approvals.revoke("cert")
        assertTrue(approvals.forget("n1"))
        assertTrue(ShareApprovals(file()).nodes().isEmpty())
    }

    @Test
    fun a_source_which_removes_itself_leaves_nothing() {
        val approvals = ShareApprovals(file())
        approvals.approve("cert", "a1", "n1", "pc", "d1")
        assertFalse(approvals.forget("n9"))
        assertTrue(approvals.forget("n1"))
        assertTrue(approvals.all().isEmpty())
        assertFalse(approvals.isRefused("cert", "a1"))
    }
}
