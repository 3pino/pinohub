package dev.pinohub.hub.share

import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * The file of the core's rule which opens the port of sharing to the approved nodes' addresses only
 * (`ConfigBuilder`). The core follows it when it is replaced. A core does not start with a rule-set file which is
 * missing or damaged, so it is written before every start.
 */
object ShareRules {
    /** As [ShareServer] listens and the PC connects (`share/wire.rs`): below the ports an OS gives out by itself. */
    const val PORT = 27824

    fun json(addresses: Collection<String>): String {
        val rules = JSONArray()
        // With no address there is no rule: an empty list of sources would match everyone
        if (addresses.isNotEmpty()) {
            val sources = JSONArray()
            addresses.sorted().forEach { sources.put(it + if (':' in it) "/128" else "/32") }
            rules.put(
                JSONObject()
                    .put("type", "logical")
                    .put("mode", "and")
                    .put(
                        "rules",
                        JSONArray()
                            .put(JSONObject().put("port", JSONArray().put(PORT)))
                            .put(JSONObject().put("source_ip_cidr", sources)),
                    ),
            )
        }
        return JSONObject().put("version", 3).put("rules", rules).toString()
    }

    /** Replaces the file in one step. It is not removed: the core would keep what it last read. */
    fun write(file: File, addresses: Collection<String>): Boolean = runCatching {
        val next = json(addresses)
        if (file.isFile && file.readText() == next) {
            true
        } else {
            file.parentFile?.mkdirs()
            val temporary = File(file.path + ".tmp")
            temporary.writeText(next)
            temporary.renameTo(file)
        }
    }.getOrDefault(false)
}
