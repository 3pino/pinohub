package dev.pinohub.hub.share

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Which certificates may control this device, and from which nodes. Kept in [file], which is left out of backups.
 * A refusal is of one addition ([Approval.add]): the user of the source can add this device again and be asked.
 * A source whose approval was taken back is still let to the port until it heard that ([told]): it connects again
 * by itself, and is told `unapproved` there.
 */
class ShareApprovals(private val file: File) {
    companion object {
        fun file(ctx: Context) = File(ctx.noBackupFilesDir, "share.json")
    }

    /** [name] is the first source node's, [device] its ID on the server. */
    data class Approval(val cert: String, val add: String, val nodes: Set<String>, val name: String, val device: String)

    private val approved = LinkedHashMap<String, Approval>()
    private val refused = LinkedHashSet<Pair<String, String>>()

    /** The nodes of the revoked certificates which were not told. */
    private val untold = LinkedHashMap<String, Set<String>>()

    private fun JSONArray.strings() = (0 until length()).map(::getString).toSet()

    init {
        runCatching {
            val saved = JSONObject(file.readText())
            saved.optJSONArray("approved")?.objects()?.forEach {
                val approval = Approval(
                    it.getString("cert"), it.getString("add"), it.getJSONArray("nodes").strings(),
                    it.getString("name"), it.getString("device"),
                )
                approved[approval.cert] = approval
            }
            saved.optJSONArray("refused")?.objects()?.forEach { refused.add(it.getString("cert") to it.getString("add")) }
            saved.optJSONArray("untold")?.objects()?.forEach {
                untold[it.getString("cert")] = it.getJSONArray("nodes").strings()
            }
        }
    }

    private fun JSONArray.objects() = (0 until length()).map(::getJSONObject)

    @Synchronized
    fun all(): List<Approval> = approved.values.toList()

    @Synchronized
    fun of(cert: String): Approval? = approved[cert]

    /** The nodes which the core lets to the port. */
    @Synchronized
    fun nodes(): Set<String> = (approved.values.flatMap { it.nodes } + untold.values.flatten()).toSet()

    @Synchronized
    fun isRefused(cert: String, add: String) = (cert to add) in refused

    @Synchronized
    fun approve(cert: String, add: String, node: String, name: String, device: String) {
        val before = approved[cert]
        approved[cert] = Approval(cert, add, before?.nodes.orEmpty() + node, before?.name ?: name, device)
        refused.removeAll { it.first == cert }
        untold.remove(cert)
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
        untold[gone.cert] = gone.nodes
        save()
        return gone
    }

    /** The revoked [cert] heard that its approval was taken back. */
    @Synchronized
    fun told(cert: String) {
        if (untold.remove(cert) != null) save()
    }

    /** The source [node] no longer controls this device: nothing of it is kept, so a new addition asks again. */
    @Synchronized
    fun forget(node: String): Boolean {
        val gone = approved.values.filter { node in it.nodes }.map { it.cert }
        gone.forEach { cert ->
            approved.remove(cert)
            refused.removeAll { it.first == cert }
        }
        // It says so itself: nothing is left to tell it
        val heard = untold.values.removeAll { node in it }
        if (gone.isNotEmpty() || heard) save()
        return gone.isNotEmpty() || heard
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
            .put(
                "untold",
                JSONArray().also { list ->
                    untold.forEach { (cert, nodes) ->
                        list.put(JSONObject().put("cert", cert).put("nodes", JSONArray(nodes.toList())))
                    }
                },
            )
        file.parentFile?.mkdirs()
        val next = File(file.path + ".tmp")
        next.writeText(saved.toString())
        next.renameTo(file)
    }
}
