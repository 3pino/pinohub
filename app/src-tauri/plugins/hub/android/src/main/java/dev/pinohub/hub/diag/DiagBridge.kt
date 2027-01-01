package dev.pinohub.hub.diag

import android.content.Context
import dev.pinohub.hub.core.Core
import dev.threepino.diag.DiagSections
import org.json.JSONObject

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
