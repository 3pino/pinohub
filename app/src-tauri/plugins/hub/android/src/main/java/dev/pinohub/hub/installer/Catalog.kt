package dev.pinohub.hub.installer

/**
 * The apps pinohub installs and updates through Shizuku. Each one comes from the GitHub
 * releases of one repository, and its APK must be signed with the pinned certificate
 * (SHA-256 of the signing certificate, lower-case hex). A wrong signer is never installed,
 * whether or not the app is installed yet.
 */
object Catalog {
    data class Entry(
        val id: String,
        val name: String,
        val pkg: String,
        /** owner/name on GitHub. */
        val repo: String,
        /** The signing certificate's SHA-256 (lower-case hex, no separators). */
        val certSha256: String,
        val description: String,
        /** Shown in the app list only when the beta channel is enabled. */
        val betaOnly: Boolean = false,
    ) {
        /** The APK of a release, as the shared `android-apk` action names it (3pino/works). */
        fun assetName(version: String) = "${id}_${version}_android-arm64.apk"

        fun downloadUrl(tag: String) =
            "https://github.com/$repo/releases/download/$tag/${assetName(versionOf(tag))}"

        fun releasesUrl() = "https://github.com/$repo/releases"
    }

    val ENTRIES = listOf(
        Entry(
            "pinohub", "Pinohub", "dev.pinohub.app", "3pino/pinohub",
            "2b0856cd4386f55663dc70990758ed3e7ad82a8e59c2a1ef8b0e48983ce6ca96",
            "このアプリ",
        ),
        Entry(
            "disnans", "Disnans", "dev.disnans.app", "3pino/disnans",
            "15771734dbc0a19dd55ea5d09e16593041533a4bf7c320bfc821eeb7d68fc540",
            "Discord の代わりの SNS",
        ),
        Entry(
            "fixplor", "Fixplor", "dev.fixplor.app", "3pino/fixplor",
            "845172415d08d48f687383ff630f9fda4663090201574b378b1f66e9efbf9af6",
            "ファイルエクスプローラー",
        ),
        Entry(
            "offsave", "Offsave", "dev.offsave.app", "3pino/offsave",
            "c8320a2ab0a5f898665a9ee64f3b285338293af4bc60c641b5392c31bb1ade0a",
            "友達どうしで、スクリーンタイムを見守る",
        ),
        Entry(
            "widfull", "Widfull", "dev.widfull.app", "3pino/widfull",
            "702ec5db7b391964865458e3456b9b87348e3c33a499aafd2ac21a1680085d37",
            "ロック画面・通知・ランチャーのカスタム",
            betaOnly = true,
        ),
    )

    fun entries(beta: Boolean): List<Entry> = if (beta) ENTRIES else ENTRIES.filterNot { it.betaOnly }

    fun byId(id: String): Entry? = ENTRIES.find { it.id == id }

    /** `v1.2.3` -> `1.2.3`. */
    fun versionOf(tag: String): String = tag.removePrefix("v")

    /**
     * The tag in the address GitHub redirects `/releases/latest` to
     * (`https://github.com/<repo>/releases/tag/<tag>`); null for anything else.
     */
    fun tagFromLatestRedirect(repo: String, location: String?): String? {
        if (location == null) return null
        val prefix = "https://github.com/$repo/releases/tag/"
        if (!location.startsWith(prefix)) return null
        val tag = location.removePrefix(prefix).substringBefore('?').substringBefore('#')
        return tag.takeIf { TAG.matches(it) }
    }

    /** Looks like a release tag (`v1.2.3`, `v0.2.0-beta.1`). */
    fun isTag(tag: String): Boolean = TAG.matches(tag)

    private val TAG = Regex("""v?\d+(\.\d+){1,3}([-+][0-9A-Za-z.\-]+)?""")

    /**
     * Compares dotted versions (`0.2.10` > `0.2.9`). A pre-release suffix sorts before the
     * release, and pre-releases compare part by part as semver does (`beta.10` > `beta.9`).
     * Unparsable parts count as 0. For vX.Y.Z, the same order as compareVersions of
     * app-kit-web's core/semver, which the screen uses.
     */
    fun compareVersions(a: String, b: String): Int {
        fun split(v: String): Pair<List<Int>, String> {
            val s = v.removePrefix("v").substringBefore('+')
            val core = s.substringBefore('-')
            val pre = s.substringAfter('-', "")
            return core.split('.').map { it.toIntOrNull() ?: 0 } to pre
        }
        val (ca, pa) = split(a)
        val (cb, pb) = split(b)
        for (i in 0 until maxOf(ca.size, cb.size)) {
            val d = (ca.getOrElse(i) { 0 }).compareTo(cb.getOrElse(i) { 0 })
            if (d != 0) return d
        }
        if (pa.isEmpty() && pb.isNotEmpty()) return 1
        if (pa.isNotEmpty() && pb.isEmpty()) return -1
        val xa = pa.split('.')
        val xb = pb.split('.')
        for (i in 0 until maxOf(xa.size, xb.size)) {
            val p = xa.getOrNull(i) ?: return -1
            val q = xb.getOrNull(i) ?: return 1
            val np = p.toLongOrNull()
            val nq = q.toLongOrNull()
            val d = when {
                np != null && nq != null -> np.compareTo(nq)
                np != null -> -1
                nq != null -> 1
                else -> p.compareTo(q)
            }
            if (d != 0) return d
        }
        return 0
    }

    /**
     * The tags in a repository's `releases.atom` (the newest releases, pre-releases included;
     * no API, so no rate limit). Only tags that look like versions.
     */
    fun tagsFromAtom(repo: String, atom: String): List<String> {
        val prefix = Regex.escape("https://github.com/$repo/releases/tag/")
        return Regex("""<link[^>]*href="$prefix([^"?#]+)"""").findAll(atom)
            .map { java.net.URLDecoder.decode(it.groupValues[1], "UTF-8") }
            .filter { TAG.matches(it) }
            .distinct()
            .toList()
    }

    /** `AB:cd:...` or `abcd...` -> `abcd...`. */
    fun normalizeCert(hex: String): String = hex.replace(":", "").lowercase()
}
