package dev.pinohub.hub.copy

import java.security.MessageDigest

/** The copy watcher's decisions that need no Android (tested in CopyRulesTest). */
object CopyRules {
    private const val DENIAL = "Denying clipboard access to "
    private val PROCESS_UID_LINE = Regex("""^[VDIWEFS]\(\s*([^:\s]+):\s*\d+\)""")

    const val OVERLAY_ITEM = "overlay"
    const val READ_LOGS_ITEM = "permission:android.permission.READ_LOGS"

    /** Same value as `ClipDescription.EXTRA_IS_SENSITIVE` (API 33+), usable on older APIs too. */
    const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"

    /** Android 13+ LogcatManagerService.STATUS_EXPIRATION_TIMEOUT_MILLIS (60 s). */
    const val DENY_COOLDOWN_MS = 60_000L

    /** Ignore denial lines shortly after Pinohub writes to the clipboard itself (suppresses OS paste toast). */
    const val OWN_COPY_MS = 3_000L

    /** Coalesce duplicate denial lines emitted milliseconds apart for a single copy without dropping rapid copies. */
    const val READ_DEBOUNCE_MS = 150L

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

    /** Action to take when the app is open in the foreground or the user presses resume. */
    enum class ForegroundAction { IGNORE, START_NOW, WAIT_COOLDOWN }

    /** Which silent Pinohub Clip status notification corresponds to a watch state. */
    enum class NoticeKind { NONE, STOPPED, NO_PERMISSION }

    /** Remaining milliseconds of Android 13+'s 60-second cached denial, or 0 when retrying may prompt again. */
    fun denyCooldownRemainingMs(
        state: WatchState,
        sdk: Int,
        elapsedMs: Long,
        deniedAtMs: Long?,
        retryPending: Boolean = false,
    ): Long {
        if (sdk < 33 || deniedAtMs == null) return 0L
        if (state != WatchState.DENIED && !retryPending) return 0L
        return (DENY_COOLDOWN_MS - (elapsedMs - deniedAtMs)).coerceAtLeast(0L)
    }

    /**
     * Decides what a foreground open or manual resume should do without reopening logcat during the 60-second denial
     * cache on Android 13+. Pressing resume during cooldown waits and prompts once the cooldown ends.
     */
    fun foregroundAction(
        wanted: Boolean,
        hasPermissions: Boolean,
        state: WatchState,
        sdk: Int,
        elapsedMs: Long,
        deniedAtMs: Long?,
        retryPending: Boolean,
        manual: Boolean,
    ): ForegroundAction {
        if (!wanted || !hasPermissions || state == WatchState.RUNNING) return ForegroundAction.IGNORE
        if (state == WatchState.STARTING) {
            return if (retryPending) {
                val remaining = denyCooldownRemainingMs(state, sdk, elapsedMs, deniedAtMs, retryPending = true)
                if (remaining > 0L) ForegroundAction.WAIT_COOLDOWN else ForegroundAction.START_NOW
            } else {
                ForegroundAction.IGNORE
            }
        }
        val cooldown = denyCooldownRemainingMs(state, sdk, elapsedMs, deniedAtMs, retryPending)
        if (state == WatchState.DENIED) {
            if (cooldown == 0L) return ForegroundAction.START_NOW
            return if (manual || retryPending) ForegroundAction.WAIT_COOLDOWN else ForegroundAction.IGNORE
        }
        if (retryPending && cooldown > 0L) return ForegroundAction.WAIT_COOLDOWN
        return ForegroundAction.START_NOW
    }

    /** Which silent status notification should be shown in the Pinohub Clip channel for [state]. */
    fun noticeKind(state: WatchState): NoticeKind = when (state) {
        WatchState.NEEDS_OPEN, WatchState.DENIED, WatchState.STOPPED -> NoticeKind.STOPPED
        WatchState.NO_PERMISSION -> NoticeKind.NO_PERMISSION
        WatchState.OFF, WatchState.STARTING, WatchState.RUNNING -> NoticeKind.NONE
    }

    /** Initial state when the core process starts. */
    fun statusOnResume(wanted: Boolean, hasOverlay: Boolean, hasReadLogs: Boolean, sdk: Int): WatchState = when {
        !wanted -> WatchState.OFF
        !hasOverlay || !hasReadLogs -> WatchState.NO_PERMISSION
        canStartInBackground(sdk) -> WatchState.STARTING
        else -> WatchState.NEEDS_OPEN
    }

    /** Whether a denial line happened right after Pinohub itself wrote to the clipboard. */
    fun isWithinOwnCopy(elapsedMs: Long, ownAtMs: Long?): Boolean =
        ownAtMs != null && elapsedMs - ownAtMs < OWN_COPY_MS

    /** Fingerprint of a text clip (SHA-256 hex, without retaining raw clipboard text in memory). */
    fun textSignature(text: String): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))
        return "text:" + digest.joinToString("") { "%02x".format(it) }
    }

    /** Fingerprint of a content URI clip. */
    fun uriSignature(uri: String): String = "uri:$uri"

    /** Fingerprint for a captured clip matching the existing send priority (non-blank text before URI). */
    fun clipSignature(text: String?, uri: String?): String? = when {
        !text.isNullOrBlank() -> textSignature(text)
        !uri.isNullOrEmpty() -> uriSignature(uri)
        else -> null
    }

    /** Whether a captured clip should be sent automatically (skips sensitive, empty, duplicate, and echoed clips). */
    fun shouldSendClip(
        signature: String?,
        isSensitive: Boolean,
        lastSignature: String?,
        inFlightSignature: String?,
    ): Boolean {
        if (isSensitive || signature == null) return false
        return signature != lastSignature && signature != inFlightSignature
    }
}
