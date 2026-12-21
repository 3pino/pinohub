package dev.pinohub.hub.copy

import org.json.JSONObject

/** The copy button's decisions that need no Android (tested in CopyRulesTest). */
object CopyRules {
    /** A longer text is the content of what was tapped (a message, a page), not a button's name. */
    const val MAX_LABEL = 30

    private val ENGLISH = Regex("\\bcopy\\b", RegexOption.IGNORE_CASE)

    /** Whether a tapped thing's text names a copy (「コピー」「リンクをコピー」「Copy」「Copy link」). */
    fun isCopyLabel(label: CharSequence?): Boolean {
        val t = label?.toString()?.trim() ?: return false
        if (t.isEmpty() || t.length > MAX_LABEL) return false
        if (t.contains("コピー")) return !t.contains("コピーライト")
        return ENGLISH.containsMatchIn(t)
    }

    /**
     * Where the button goes: its upper left, so that its center is at ([cx], [cy]) and it stays on the screen
     * ([width] x [height]). Without a place (the tapped thing did not say where it was), low in the middle.
     */
    fun place(cx: Int?, cy: Int?, size: Int, width: Int, height: Int): Pair<Int, Int> {
        val x = (cx ?: (width / 2)) - size / 2
        val y = (cy ?: (height * 3 / 4)) - size / 2
        return x.coerceIn(0, (width - size).coerceAtLeast(0)) to y.coerceIn(0, (height - size).coerceAtLeast(0))
    }

    /** The Android packages of Offsave's shared settings (`{"pause_apps":["android:jp.ne.paypay.android.app"]}`). */
    fun pausePackages(json: String): Set<String> {
        val list = JSONObject(json).optJSONArray("pause_apps") ?: return emptySet()
        return (0 until list.length())
            .map { list.optString(it) }
            .filter { it.startsWith("android:") }
            .map { it.removePrefix("android:") }
            .filter { it.isNotEmpty() }
            .toSet()
    }
}

/**
 * `enabled_accessibility_services` (colon-separated `package/class`, the class may be short, `.Name`): only
 * Pinohub's own entry is taken out or put back; the other apps' (Offsave, a password manager) are kept.
 */
object ServiceList {
    fun isSame(entry: String, pkg: String, cls: String): Boolean {
        val parts = entry.trim().split('/', limit = 2)
        if (parts.size != 2) return false
        val full = if (parts[1].startsWith(".")) parts[0] + parts[1] else parts[1]
        return parts[0] == pkg && full == cls
    }

    private fun entries(value: String?): List<String> =
        value.orEmpty().split(':').map { it.trim() }.filter { it.isNotEmpty() && !it.equals("null", ignoreCase = true) }

    /** Without this service. Null when nothing is left (the setting is then removed, not left empty). */
    fun without(value: String?, pkg: String, cls: String): String? =
        entries(value).filter { !isSame(it, pkg, cls) }.joinToString(":").ifEmpty { null }

    /** With this service (as it was when it is there already). */
    fun with(value: String?, pkg: String, cls: String): String {
        val others = entries(value)
        return if (others.any { isSame(it, pkg, cls) }) others.joinToString(":") else (others + "$pkg/$cls").joinToString(":")
    }

    fun contains(value: String?, pkg: String, cls: String): Boolean = entries(value).any { isSame(it, pkg, cls) }
}

/** When a pause ends (the same rules as Offsave's, so that both come back together). */
object PausePlan {
    /** Past this, the service comes back even with the app still in front. */
    const val MAX_MS = 30 * 60_000L

    /** How long the app in front may stay unknown (while apps are switched). */
    const val UNKNOWN_GRACE_MS = 3_000L

    sealed class Step {
        /** Goes on; [pkg] is the app to pause for, in front now. */
        data class Keep(val pkg: String) : Step()
        object End : Step()
    }

    /**
     * @param fg the app in front (null: not known)
     * @param ignored what does not count as in front (a permission dialog, the keyboard): the pause goes on
     * @param unknownMs how long [fg] has been unknown
     */
    fun next(
        fg: String?,
        current: String,
        pausePackages: Set<String>,
        ignored: Set<String>,
        screenOn: Boolean,
        elapsedMs: Long,
        unknownMs: Long,
    ): Step = when {
        !screenOn || elapsedMs > MAX_MS -> Step.End
        fg == null -> if (unknownMs > UNKNOWN_GRACE_MS) Step.End else Step.Keep(current)
        fg in ignored -> Step.Keep(current)
        fg in pausePackages -> Step.Keep(fg)
        else -> Step.End
    }
}
