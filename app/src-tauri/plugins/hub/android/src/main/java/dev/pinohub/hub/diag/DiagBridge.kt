package dev.pinohub.hub.diag

import android.content.Context
import dev.pinohub.hub.core.Core
import dev.threepino.diag.DiagSections
import org.json.JSONObject

/**
 * The screen's side of the diagnostic report: the core's sections, asked through CoreProvider as the report is made.
 * tauri-kit puts them in the report in the order of their titles, each with a time limit of its own (a core that does
 * not answer shows as `(timeout)` and does not stop the rest).
 */
object DiagBridge {
    /** The titles [DiagReport.section] knows. */
    val SECTIONS = listOf(
        "Pinohub Clip",
        "config (secrets masked)",
        "connection test",
        "device and networks",
        "external IP",
        "processes and memory",
        "status",
        "threads",
    )

    fun register(context: Context) {
        val app = context.applicationContext
        for (name in SECTIONS) {
            DiagSections.register(name) {
                Core.call(app, "diag_section", JSONObject().put("name", name)).optString("text")
            }
        }
    }
}
