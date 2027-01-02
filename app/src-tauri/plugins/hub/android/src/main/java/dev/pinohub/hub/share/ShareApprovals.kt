package dev.pinohub.hub.share

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Which certificates may control this device, and from which nodes. Kept in [file], which is left out of backups.
 * A refusal is of one addition ([Approval.add]): the user of the source can add this device again and be asked.
 */
class ShareApprovals(private val file: File) {
    companion object {
        fun file(ctx: Context) = File(ctx.noBackupFilesDir, "share.json")
    }

    /** [name] is the first source node's, [device] its ID on the server. */
    data class Approval(val cert: String, val add: String, val nodes: Set<String>, val name: String, val device: String)

    private val approved = LinkedHashMap<String, Approval>()
    private val refused = LinkedHashSet<Pair<String, String>>()

    init {
        runCatching {
            val saved = JSONObject(file.readText())
            saved.optJSONArray("approved")?.objects()?.forEach {
                val nodes = it.getJSONArray("nodes").let { list -> (0 until list.length()).map(list::getString) }
                val approval = Approval(
                    it.getString("cert"), it.getString("add"), nodes.toSet(), it.getString("name"), it.getString("device"),
                )
                approved[approval.cert] = approval
            }
            saved.optJSONArray("refused")?.objects()?.forEach { refused.add(it.getString("cert") to it.getString("add")) }
        }
    }

    private fun JSONArray.objects() = (0 until length()).map(::getJSONObject)

    @Synchronized
    fun all(): List<Approval> = approved.values.toList()

    @Synchronized
    fun of(cert: String): Approval? = approved[cert]

    /** The nodes which the core lets to the port. */
    @Synchronized
    fun nodes(): Set<String> = approved.values.flatMap { it.nodes }.toSet()

    @Synchronized
    fun isRefused(cert: String, add: String) = (cert to add) in refused

    @Synchronized
    fun approve(cert: String, add: String, node: String, name: String, device: String) {
        val before = approved[cert]
        approved[cert] = Approval(cert, add, before?.nodes.orEmpty() + node, before?.name ?: name, device)
        refused.removeAll { it.first == cert }
        save()
    }

    @Synchronized
    fun refuse(cert: String, add: String) {
        refused.add(cert to add)
        save()
    }

    /** The user takes the approval back: that addition is not asked about again. */
    @Synchronized
    fun revoke(cert: String): Approval? {
        val gone = approved.remove(cert) ?: return null
        refused.add(gone.cert to gone.add)
        save()
        return gone
    }

    /** The source [node] no longer controls this device: nothing of it is kept, so a new addition asks again. */
    @Synchronized
    fun forget(node: String): Boolean {
        val gone = approved.values.filter { node in it.nodes }.map { it.cert }
        gone.forEach { cert ->
            approved.remove(cert)
            refused.removeAll { it.first == cert }
        }
        if (gone.isNotEmpty()) save()
        return gone.isNotEmpty()
    }

    private fun save() {
        val saved = JSONObject()
            .put(
                "approved",
                JSONArray().also { list ->
                    approved.values.forEach {
                        list.put(
                            JSONObject().put("cert", it.cert).put("add", it.add).put("nodes", JSONArray(it.nodes.toList()))
                                .put("name", it.name).put("device", it.device),
                        )
                    }
                },
            )
            .put(
                "refused",
                JSONArray().also { list ->
                    refused.forEach { list.put(JSONObject().put("cert", it.first).put("add", it.second)) }
                },
            )
        file.parentFile?.mkdirs()
        val next = File(file.path + ".tmp")
        next.writeText(saved.toString())
        next.renameTo(file)
    }
}
