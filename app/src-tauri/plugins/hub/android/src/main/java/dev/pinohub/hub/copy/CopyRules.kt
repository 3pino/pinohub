package dev.pinohub.hub.copy

/** The copy button's decisions that need no Android (tested in CopyRulesTest). */
object CopyRules {
    private const val DENIAL = "Denying clipboard access to "

    /**
     * Whether a line of the system's log says the clipboard changed while [pkg] was not in front: Android's clipboard
     * service skips the change listener of an app in the background, and writes this line for it
     * (`Denying clipboard access to dev.pinohub.app, application is not in focus …`).
     */
    fun isClipChange(line: String, pkg: String): Boolean {
        val at = line.indexOf(DENIAL + pkg)
        if (at < 0) return false
        val next = line.getOrNull(at + DENIAL.length + pkg.length)
        return next == null || next == ',' || next.isWhitespace()
    }

    /**
     * The `-T` of logcat for [epochMs]: only the lines from then on (`<seconds>.<milliseconds>`), so that a change
     * from before the watch began does not count.
     */
    fun logcatSince(epochMs: Long): String = String.format(java.util.Locale.US, "%d.%03d", epochMs / 1000, epochMs % 1000)

    /** Where the button goes (its upper left): at the right edge, two thirds down the screen ([width] x [height]). */
    fun place(size: Int, margin: Int, width: Int, height: Int): Pair<Int, Int> {
        val x = width - size - margin
        val y = height * 2 / 3 - size / 2
        return x.coerceIn(0, (width - size).coerceAtLeast(0)) to y.coerceIn(0, (height - size).coerceAtLeast(0))
    }
}
