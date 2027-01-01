package dev.pinohub.hub.sync

import dev.pinohub.hub.installer.Catalog
import org.json.JSONArray
import org.json.JSONObject

/**
 * The apps of 「アプリの設定」 on a phone: those which keep a copy of their settings in the shared storage. A version of
 * before [App.since] would write this device's own values into it, or take another device's, so its settings are left
 * alone until it is updated. An app which is not installed is not left out: its settings are there when it is.
 */
internal object SyncApps {
    private class App(val id: String, val pkg: String, val since: String)

    private val APPS = listOf(
        App("fixplor", "dev.fixplor.app", "0.1.80-beta.5"),
        App("widfull", "dev.widfull.app", "0.0.4-beta.1"),
    )

    /** `{ ready, outdated }`, as src-tauri/src/sync reads it. [version]: the installed version of a package, or null. */
    fun said(version: (String) -> String?): JSONObject {
        val (outdated, ready) = APPS.partition { app ->
            version(app.pkg)?.let { Catalog.compareVersions(it, app.since) < 0 } == true
        }
        return JSONObject()
            // The themes (`shared`) are pinohub's own to give: always ready
            .put("ready", JSONArray(ready.map { it.id } + "shared"))
            .put("outdated", JSONArray(outdated.map { it.id }))
    }
}
