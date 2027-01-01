package dev.pinohub.hub.share

import org.json.JSONObject

/**
 * What devices say to each other through the server (its `peer` messages), the same as the PC's `share/signal.rs`.
 * Nothing of it is trusted: [node] is the sender's stable ID, which is looked up in this device's own list.
 */
sealed class ShareSignal {
    abstract val node: String

    /** [add] is new each time the user adds this device on the sender. */
    data class Request(override val node: String, val to: String, val cert: String, val add: String) : ShareSignal()

    data class Pending(override val node: String) : ShareSignal()

    /** [peer] is the node which asked. */
    data class Approved(override val node: String, val cert: String, val peer: String) : ShareSignal()

    data class Denied(override val node: String) : ShareSignal()

    data class Removed(override val node: String) : ShareSignal()

    fun data(): JSONObject {
        val data = JSONObject().put("node", node)
        return when (this) {
            is Request -> data.put("share", "request").put("to", to).put("cert", cert).put("add", add)
            is Pending -> data.put("share", "pending")
            is Approved -> data.put("share", "approved").put("cert", cert).put("peer", peer)
            is Denied -> data.put("share", "denied")
            is Removed -> data.put("share", "removed")
        }
    }

    companion object {
        fun read(data: JSONObject): ShareSignal? {
            fun text(key: String) = (data.opt(key) as? String)?.takeIf { it.isNotEmpty() }
            val node = text("node") ?: return null
            return when (text("share")) {
                "request" -> Request(node, text("to") ?: return null, text("cert") ?: return null, text("add") ?: return null)
                "pending" -> Pending(node)
                "approved" -> Approved(node, text("cert") ?: return null, text("peer") ?: return null)
                "denied" -> Denied(node)
                "removed" -> Removed(node)
                else -> null
            }
        }
    }
}
