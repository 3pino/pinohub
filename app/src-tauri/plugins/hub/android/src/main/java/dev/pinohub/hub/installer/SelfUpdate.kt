package dev.pinohub.hub.installer

import dev.pinohub.hub.data.DataFolder
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * What pinohub leaves for its next version: whether to open the screen again, and how the apps screen's installs ended.
 * Files of this device only (`local/`: not backed up). No Android API, so it is tested on the JVM.
 */
object SelfUpdate {
    /** As long as the screen's state is restored (tauri-plugin-update-restart). */
    private const val REOPEN_WITHIN_MS = 10 * 60_000L

    private fun reopenFile(filesDir: File) = File(DataFolder.root(filesDir), "local/update-reopen.json")
    private fun resultsFile(filesDir: File) = File(DataFolder.root(filesDir), "local/update-results.json")

    /** The screen is in front and [version] is about to be replaced. */
    fun askReopen(filesDir: File, version: String, now: Long = System.currentTimeMillis()) {
        write(reopenFile(filesDir), JSONObject().put("version", version).put("at", now).toString())
    }

    /** Whether this start of [version] is to open the screen: asked shortly before, by another version. Asked once. */
    fun takeReopen(filesDir: File, version: String, now: Long = System.currentTimeMillis()): Boolean {
        val asked = read(reopenFile(filesDir))?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return false
        return asked.optString("version") != version && now - asked.optLong("at") in 0..REOPEN_WITHIN_MS
    }

    /** Before pinohub replaces itself: how the other apps' installs ended, and its own as [version] in. */
    fun keepResults(filesDir: File, results: JSONArray, version: String) {
        val all = JSONArray()
        for (i in 0 until results.length()) all.put(results.get(i))
        all.put(JSONObject().put("id", UpdateRules.SELF).put("ok", true).put("version", version))
        write(resultsFile(filesDir), all.toString())
    }

    /** What [keepResults] kept, once. Pinohub's own only when [version], the one that runs, is it. */
    fun takeResults(filesDir: File, version: String): JSONArray {
        val kept = read(resultsFile(filesDir))?.let { runCatching { JSONArray(it) }.getOrNull() } ?: return JSONArray()
        val out = JSONArray()
        for (i in 0 until kept.length()) {
            val result = kept.getJSONObject(i)
            if (result.optString("id") == UpdateRules.SELF && result.optString("version") != version) continue
            out.put(result)
        }
        return out
    }

    /** Pinohub was not replaced: nothing is left for a next version. */
    fun forget(filesDir: File) {
        reopenFile(filesDir).delete()
        resultsFile(filesDir).delete()
    }

    /** A failure loses only what is shown or opened afterwards: the update goes on. */
    private fun write(file: File, text: String) {
        runCatching {
            file.parentFile?.mkdirs()
            file.writeText(text)
        }
    }

    private fun read(file: File): String? {
        val text = runCatching { file.readText() }.getOrNull()
        file.delete()
        return text
    }
}
