package dev.pinohub.hub.diag

/**
 * What must not be in a log or in the diagnostic report. tauri-kit's report masks by key names (`auth_key`,
 * `password`, `secret`, ...) and by known token formats (`tskey-`, `privkey:`, Tailscale's sign-in links). This adds
 * what only Pinohub knows: the secrets themselves (an auth key of another control server has no known format), the
 * tailnet's other keys, and another control server's sign-in links. A PC does the same (src-tauri/src/diag/mask.rs).
 */
object DiagMask {
    const val REDACTED = "[REDACTED]"

    /** Shorter values are not masked by value: they would blank unrelated text. */
    private const val MIN_SECRET_CHARS = 4

    private val KEYS = Regex("(nodekey|privkey|mkey|discokey|nlpub|chalpub):[A-Za-z0-9+/=_-]+")

    /** headscale's sign-in link: `<control url>/register/<key>`. */
    private val REGISTER = Regex("/register/(?!\\[REDACTED])[^\\s\"'<>?#\\\\]+")

    /** [text] with [secrets], keys and sign-in links replaced. For whole lines: a cut secret does not match. */
    fun mask(text: String, secrets: List<String>): String {
        var out = text
        // The longer first: a secret that holds another is replaced whole
        secrets.map { it.trim() }.filter { it.length >= MIN_SECRET_CHARS }.sortedByDescending { it.length }
            .forEach { out = out.replace(it, REDACTED) }
        out = KEYS.replace(out) { "${it.groupValues[1]}:$REDACTED" }
        return REGISTER.replace(out) { "/register/$REDACTED" }
    }
}
