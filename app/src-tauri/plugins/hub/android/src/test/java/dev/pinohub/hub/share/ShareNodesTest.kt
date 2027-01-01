package dev.pinohub.hub.share

import dev.pinohub.hub.share.ShareNodes.Raw
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.util.Base64

class ShareNodesTest {
    private fun state(profiles: String) = JSONObject()
        .put("_profiles", Base64.getEncoder().encodeToString(profiles.toByteArray()))
        .toString()

    private val mine = state(
        """{"1":{"NodeID":"nOLD","UserProfile":{"LoginName":"bob@github"}},
            "2":{"NodeID":"nME","UserProfile":{"LoginName":"alice@github"}}}""",
    )

    @Test
    fun the_login_is_the_one_of_this_nodes_profile() {
        assertEquals("alice@github", ShareNodes.stateLogin(mine, "nME"))
        assertNull(ShareNodes.stateLogin(mine, "nNEW"))
        assertNull(ShareNodes.stateLogin("{}", "nME"))
        val tagged = state("""{"1":{"NodeID":"nME","UserProfile":{"LoginName":"tagged-devices"}}}""")
        assertNull(ShareNodes.stateLogin(tagged, "nME"))
    }

    @Test
    fun only_the_users_own_nodes_of_this_tailnet_count() {
        fun node(id: String, dns: String, login: String = "alice@github", sharee: Boolean = false) =
            Raw(id, dns, listOf("100.64.0.2"), login, sharee)
        val tailnet = ShareNodes.tailnet(
            Raw("nME", "phone.tail1.ts.net.", listOf("100.64.0.1")),
            listOf(
                node("n1", "pc.tail1.ts.net."),
                node("n2", "bob.tail1.ts.net.", login = "bob@github"),
                node("n3", "server.tail1.ts.net.", login = "tagged-devices"),
                node("n4", "pc.other.ts.net."),
                node("n5", "guest.tail1.ts.net.", sharee = true),
            ),
            mine,
        )!!
        assertEquals("nME", tailnet.me)
        assertEquals(listOf(ShareNodes.Node("n1", "pc", listOf("100.64.0.2"))), tailnet.devices)
    }
}
