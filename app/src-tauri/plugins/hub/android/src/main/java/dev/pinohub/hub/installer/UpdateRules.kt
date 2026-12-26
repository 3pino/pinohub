package dev.pinohub.hub.installer

/** Whether pinohub takes an app's request to update itself ([AppUpdates]). No Android API, so it is tested on the JVM. */
object UpdateRules {
    /** Pinohub's own entry of the catalog. */
    const val SELF = "pinohub"

    /** Why the request is refused (`bad_tag`, `not_newer`, `self`); null when pinohub takes it. */
    fun refusal(entry: Catalog.Entry, tag: String?, installed: String?): String? {
        // pinohub updates itself from its own screen
        if (entry.id == SELF) return "self"
        if (tag == null || !Catalog.isTag(tag)) return "bad_tag"
        // Never a downgrade, nor the same version again
        if (installed != null && Catalog.compareVersions(Catalog.versionOf(tag), installed) <= 0) return "not_newer"
        return null
    }
}
