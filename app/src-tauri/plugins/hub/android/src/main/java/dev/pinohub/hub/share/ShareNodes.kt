package dev.pinohub.hub.share

import org.json.JSONObject
import java.util.Base64

/**
 * The user's own devices on the tailnet: the only ones which can control this one (development/share.md, the same
 * rules as the PC's `share/devices.rs`). Nothing here is taken from the server.
 */
object ShareNodes {
    /** What Tailscale calls the user of a node with tags. */
    private const val TAGGED = "tagged-devices"

    /** A node as the core has it. [login] is empty for this node: the core does not say its user. */
    data class Raw(
        val id: String,
        val dns: String,
        val ips: List<String>,
        val login: String = "",
        val sharee: Boolean = false,
    )

    /** [name]: the first label of its DNS name, which no other node of the tailnet has. */
    data class Node(val id: String, val name: String, val ips: List<String>)

    /** This node's stable ID and the other nodes of the user. */
    data class Tailnet(val me: String, val devices: List<Node>)

    private fun split(dns: String): Pair<String, String>? {
        val full = dns.trimEnd('.')
        val name = full.substringBefore('.')
        val domain = full.substringAfter('.', "")
        return if (name.isEmpty() || domain.isEmpty()) null else name to domain
    }

    /** [state]: the core's `tailscaled.state`. Null when this node's user cannot be told. */
    fun tailnet(me: Raw, others: List<Raw>, state: String): Tailnet? {
        val login = stateLogin(state, me.id) ?: return null
        val domain = split(me.dns)?.second ?: return null
        val devices = others.mapNotNull { node ->
            val (name, theirs) = split(node.dns) ?: return@mapNotNull null
            val own = node.login == login && !node.sharee && theirs.equals(domain, ignoreCase = true) &&
                node.id.isNotEmpty() && node.id != me.id && node.ips.isNotEmpty()
            if (own) Node(node.id, name, node.ips) else null
        }
        return Tailnet(me.id, devices)
    }

    /**
     * The login of the node [me]. Only a profile of this very node counts: the state can be of an earlier login.
     */
    fun stateLogin(state: String, me: String): String? = runCatching {
        val profiles = JSONObject(String(Base64.getDecoder().decode(JSONObject(state).getString("_profiles"))))
        val logins = profiles.keys().asSequence()
            .mapNotNull { profiles.optJSONObject(it) }
            .filter { it.optString("NodeID") == me }
            .mapNotNull { it.optJSONObject("UserProfile")?.optString("LoginName") }
            .toSet()
        logins.singleOrNull()?.takeIf { it.isNotEmpty() && it != TAGGED && me.isNotEmpty() }
    }.getOrNull()
}
