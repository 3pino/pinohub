package dev.pinohub.hub.copy

import kotlin.math.roundToInt

/** The copy button's decisions that need no Android (tested in CopyRulesTest). */
object CopyRules {
    private const val DENIAL = "Denying clipboard access to "
    private val PROCESS_UID_LINE = Regex("""^[VDIWEFS]\(\s*([^:\s]+):\s*\d+\)""")

    const val OVERLAY_ITEM = "overlay"
    const val READ_LOGS_ITEM = "permission:android.permission.READ_LOGS"

    /** Android 13+ LogcatManagerService.STATUS_EXPIRATION_TIMEOUT_MILLIS (60 s). */
    const val DENY_COOLDOWN_MS = 60_000L

    /** State of the logcat watcher in the core process. */
    enum class WatchState(val code: String) {
        OFF("off"),
        NO_PERMISSION("no_permission"),
        NEEDS_OPEN("needs_open"),
        STARTING("starting"),
        RUNNING("running"),
        DENIED("denied"),
        STOPPED("stopped"),
    }

    /** Saved position as fractions (0..1) of the button's allowed travel range, so it survives rotation and resizes. */
    data class Position(val x: Float, val y: Float)

    /** Allowed top-left coordinates for the button on the current screen. */
    data class Bounds(val minX: Int, val minY: Int, val maxX: Int, val maxY: Int)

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

    /**
     * Filter passed to logcat: matches KDE Connect (commit 938df620) by using `E ClipboardService` on Android 16+
     * (AOSP's liblog splits it on whitespace, matching `ClipboardService` at all levels) and `ClipboardService:E`
     * on Android 15 and earlier.
     */
    fun logcatFilter(sdk: Int): String = if (sdk >= 36) "E ClipboardService" else "ClipboardService:E"

    /** Arguments for the long-running logcat stream watching clipboard denials since [since]. */
    fun logcatArgs(since: String, sdk: Int): Array<String> =
        arrayOf("logcat", "-v", "brief", "-T", since, logcatFilter(sdk), "*:S")

    /**
     * Arguments for the short probe run before the long-running stream. On Android 13+, LogcatManagerService keeps a
     * denied reader open with `privileged_ = false` (filtering to the app's own UID only), so EOF never signals a
     * denial. This probe checks for any log line from another UID and also triggers the consent dialog once; the
     * subsequent long-running stream reuses the 60-second approval window without prompting again.
     */
    fun probeArgs(): Array<String> = arrayOf("logcat", "-d", "-b", "main,system", "-v", "process,uid", "-t", "200")

    /** Whether a `logcat -v process,uid` line came from a UID other than [myUid]. */
    fun hasOtherUidLog(line: String, myUid: Int): Boolean {
        val token = PROCESS_UID_LINE.find(line)?.groupValues?.get(1) ?: return false
        if (token == myUid.toString()) return false
        val appId = myUid % 100_000
        if (myUid >= 10_000 && appId >= 10_000) {
            val shortName = "u${myUid / 100_000}_a${appId - 10_000}"
            if (token == shortName) return false
        }
        return true
    }

    /** Outcome of the probe: only seeing another UID counts as approved. */
    fun resolveProbe(exitCode: Int, sawOtherUid: Boolean): WatchState = when {
        sawOtherUid -> WatchState.RUNNING
        exitCode == 0 -> WatchState.DENIED
        else -> WatchState.STOPPED
    }

    /** Android 12 and earlier have no LogcatManagerService prompt, so watching can start in the background. */
    fun canStartInBackground(sdk: Int): Boolean = sdk < 33

    /** Missing permissions in grant order: `overlay` first so granting `READ_LOGS` (which kills the UID) runs last. */
    fun missingPermissions(hasOverlay: Boolean, hasReadLogs: Boolean): List<String> = buildList {
        if (!hasOverlay) add(OVERLAY_ITEM)
        if (!hasReadLogs) add(READ_LOGS_ITEM)
    }

    /** Initial state when the core process starts. */
    fun statusOnResume(wanted: Boolean, hasOverlay: Boolean, hasReadLogs: Boolean, sdk: Int): WatchState = when {
        !wanted -> WatchState.OFF
        !hasOverlay || !hasReadLogs -> WatchState.NO_PERMISSION
        canStartInBackground(sdk) -> WatchState.STARTING
        else -> WatchState.NEEDS_OPEN
    }

    /** Remaining milliseconds of Android 13+'s 60-second cached denial, or 0 when retrying may prompt again. */
    fun denyCooldownRemainingMs(state: WatchState, sdk: Int, elapsedMs: Long, deniedAtMs: Long?): Long {
        if (state != WatchState.DENIED || sdk < 33 || deniedAtMs == null) return 0L
        return (DENY_COOLDOWN_MS - (elapsedMs - deniedAtMs)).coerceAtLeast(0L)
    }

    /** Whether a foreground open should start (or resume) the watcher now. Never reopens an active stream. */
    fun shouldStartFromForeground(
        wanted: Boolean,
        hasPermissions: Boolean,
        state: WatchState,
        sdk: Int,
        elapsedMs: Long,
        deniedAtMs: Long?,
    ): Boolean {
        if (!wanted || !hasPermissions) return false
        return when (state) {
            WatchState.STARTING, WatchState.RUNNING -> false
            WatchState.DENIED -> denyCooldownRemainingMs(state, sdk, elapsedMs, deniedAtMs) == 0L
            WatchState.OFF, WatchState.NO_PERMISSION, WatchState.NEEDS_OPEN, WatchState.STOPPED -> true
        }
    }

    /**
     * The allowed top-left range for a [size]x[size] button on a [width]x[height] screen, keeping clear of the given
     * system-bar / cutout insets when the remaining area fits the button.
     */
    fun bounds(
        width: Int,
        height: Int,
        size: Int,
        insetLeft: Int = 0,
        insetTop: Int = 0,
        insetRight: Int = 0,
        insetBottom: Int = 0,
    ): Bounds {
        val (minX, maxX) = axisBounds(width, size, insetLeft, insetRight)
        val (minY, maxY) = axisBounds(height, size, insetTop, insetBottom)
        return Bounds(minX, minY, maxX, maxY)
    }

    private fun axisBounds(length: Int, size: Int, startInset: Int, endInset: Int): Pair<Int, Int> {
        val rawMin = startInset.coerceAtLeast(0)
        val rawMax = length - endInset.coerceAtLeast(0) - size
        return if (rawMax >= rawMin) rawMin to rawMax else 0 to (length - size).coerceAtLeast(0)
    }

    /** Clamps a button's top-left coordinate into [bounds]. */
    fun clamp(x: Int, y: Int, bounds: Bounds): Pair<Int, Int> =
        x.coerceIn(bounds.minX, bounds.maxX) to y.coerceIn(bounds.minY, bounds.maxY)

    /**
     * Where the button goes (its upper left): at [saved] within [bounds] when valid, otherwise at the right edge,
     * two thirds down the screen ([width] x [height]).
     */
    fun place(
        size: Int,
        margin: Int,
        width: Int,
        height: Int,
        saved: Position? = null,
        bounds: Bounds = bounds(width, height, size),
    ): Pair<Int, Int> {
        if (saved != null && saved.x.isFinite() && saved.y.isFinite()) {
            val x = bounds.minX + (saved.x.coerceIn(0f, 1f) * (bounds.maxX - bounds.minX)).roundToInt()
            val y = bounds.minY + (saved.y.coerceIn(0f, 1f) * (bounds.maxY - bounds.minY)).roundToInt()
            return clamp(x, y, bounds)
        }
        val x = width - size - margin
        val y = height * 2 / 3 - size / 2
        return clamp(x, y, bounds)
    }

    /** Converts a top-left coordinate inside [bounds] to a saved [Position], keeping [previous] if an axis has no room. */
    fun toPosition(x: Int, y: Int, bounds: Bounds, previous: Position? = null): Position {
        val fx = axisFraction(x, bounds.minX, bounds.maxX, previous?.x)
        val fy = axisFraction(y, bounds.minY, bounds.maxY, previous?.y)
        return Position(fx, fy)
    }

    private fun axisFraction(value: Int, min: Int, max: Int, previous: Float?): Float =
        if (max > min) {
            ((value - min).toFloat() / (max - min)).coerceIn(0f, 1f)
        } else {
            previous?.takeIf { it.isFinite() }?.coerceIn(0f, 1f) ?: 0f
        }

    /** Whether pointer movement from the press point exceeds [touchSlop] (so the gesture is a drag, not a tap). */
    fun isDrag(dx: Float, dy: Float, touchSlop: Int): Boolean {
        val slop = touchSlop.coerceAtLeast(0).toDouble()
        return dx.toDouble() * dx + dy.toDouble() * dy > slop * slop
    }
}
