package dev.pinohub.hub.copy

import java.security.MessageDigest

/** The copy watcher's decisions that need no Android (tested in CopyRulesTest). */
object CopyRules {
    private const val DENIAL = "Denying clipboard access to "

    const val OVERLAY_ITEM = "overlay"

    /** Same value as `ClipDescription.EXTRA_IS_SENSITIVE` (API 33+), usable on older APIs too. */
    const val EXTRA_IS_SENSITIVE = "android.content.extra.IS_SENSITIVE"

    /** Ignore denial lines shortly after Pinohub writes to the clipboard itself (suppresses OS paste toast). */
    const val OWN_COPY_MS = 3_000L

    /** Coalesce duplicate denial lines emitted milliseconds apart for a single copy without dropping rapid copies. */
    const val READ_DEBOUNCE_MS = 150L

    /** Whether a ClipboardService line says the clipboard changed while [pkg] was not in front. */
    fun isClipChange(line: String, pkg: String): Boolean {
        val at = line.indexOf(DENIAL + pkg)
        if (at < 0) return false
        val next = line.getOrNull(at + DENIAL.length + pkg.length)
        return next == null || next == ',' || next.isWhitespace()
    }

    /** The `-T` of logcat for [epochMs]: lines from then on (`<seconds>.<milliseconds>`). */
    fun logcatSince(epochMs: Long): String = String.format(java.util.Locale.US, "%d.%03d", epochMs / 1000, epochMs % 1000)

    /**
     * Filter passed to logcat: matches KDE Connect (commit 938df620) by using `E ClipboardService` on Android 16+
     * (AOSP's liblog splits it on whitespace, matching `ClipboardService` at all levels) and `ClipboardService:E`
     * on Android 15 and earlier.
     */
    fun logcatFilter(sdk: Int): String = if (sdk >= 36) "E ClipboardService" else "ClipboardService:E"

    /**
     * A filter that prints nothing and marks this app's logcat in its command line, to find one left running. The
     * [uid] keeps apps and users apart.
     */
    fun logcatMark(uid: Int): String = "PinohubCopyWatch$uid:S"

    /** Arguments for the long-running logcat stream watching clipboard denials since [since]. */
    fun logcatArgs(since: String, sdk: Int, mark: String): Array<String> =
        arrayOf("logcat", "-v", "brief", "-T", since, logcatFilter(sdk), mark, "*:S")

    /** Whether a denial line happened right after Pinohub itself wrote to the clipboard (e.g. from another device). */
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

    /**
     * Whether a clip's address is of Pinohub's own files: what it put there itself (a picture from another device, a
     * copy from the history), which is never sent, also when the signature is forgotten (a restart).
     */
    fun isOwnAddress(uri: String?, pkg: String): Boolean = uri?.startsWith("content://$pkg.fileprovider/") == true

    /** Whether a clip's address can be opened and sent as a file; others (`https:` etc.) are sent as text. */
    fun isFileAddress(scheme: String?): Boolean = scheme == "content" || scheme == "file" || scheme == "android.resource"

    /** For the log: why [shouldSendClip] said no. */
    fun skipReason(signature: String?, isSensitive: Boolean): String = when {
        isSensitive -> "marked sensitive"
        signature == null -> "empty"
        else -> "same as the last clip sent or received"
    }

    /**
     * For the log: why a send failed. A file's error message can name the other app and its file, and
     * `org.json`'s quotes the text it could not read (the sent clip in the server's answer), so only
     * the error's class is kept for those.
     */
    fun failureReason(t: Throwable, isFile: Boolean, offline: Boolean): String = when {
        offline -> "not connected to the server"
        isFile || t.message == null || t is org.json.JSONException ->
            "file or network error (${t.javaClass.simpleName})"
        else -> "${t.javaClass.simpleName}: ${t.message}"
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
