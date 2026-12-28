package dev.pinohub.hub.push

import java.net.URLEncoder

/**
 * The paths of the server's clip API (pino-works-server, crates/pinohub). No Android API, so it is
 * tested on the JVM.
 */
object ClipRequests {
    /** `clips?kind=&to=&name=&mime=&device=` for sending a clip; [to] empty: only the user's own devices. */
    fun createPath(kind: String, to: List<String>, name: String, mime: String, device: String): String {
        require(kind == "text" || kind == "image" || kind == "file") { "kind: $kind" }
        val q = linkedMapOf(
            "kind" to kind,
            "to" to to.map { it.trim() }.filter { it.isNotEmpty() }.distinct().joinToString(","),
            "name" to name,
            "mime" to mime,
            "device" to device,
        )
        return "clips?" + q.entries.joinToString("&") { (k, v) -> "$k=${enc(v)}" }
    }

    /** The history, newest first; [before]: older than this clip. */
    fun listPath(before: String?, limit: Int = 50): String =
        "clips?limit=$limit" + (before?.takeIf { it.isNotEmpty() }?.let { "&before=${enc(it)}" } ?: "")

    /** One clip (`clips/<id>`) or its content (`clips/<id>/data`). Only IDs the server makes (ULID). */
    fun clipPath(id: String, data: Boolean = false): String {
        require(ID.matches(id)) { "clip id: $id" }
        return "clips/$id" + if (data) "/data" else ""
    }

    /** `image` for pictures, else `file` (texts are sent as `text`). */
    fun kindOf(mime: String): String = if (mime.lowercase().startsWith("image/")) "image" else "file"

    /**
     * A file name safe to make in the cache: no folders, no dots at the start; the ID when nothing is left. A picture
     * without a picture's extension gets the one of [mime]: the apps which paste it learn its type from the name.
     */
    fun fileNameOf(name: String, id: String, mime: String = ""): String {
        val base = name.substringAfterLast('/').substringAfterLast('\\').trim().trimStart('.').ifEmpty { id }
        val extension = PICTURES[mime.lowercase()] ?: return base
        val named = base.substringAfterLast('.', "").lowercase()
        return if (named in PICTURES.values || named == "jpeg" || named == "tiff") base else "$base.$extension"
    }

    private val PICTURES = mapOf(
        "image/png" to "png",
        "image/jpeg" to "jpg",
        "image/gif" to "gif",
        "image/webp" to "webp",
        "image/bmp" to "bmp",
        "image/heic" to "heic",
        "image/heif" to "heif",
        "image/avif" to "avif",
        "image/svg+xml" to "svg",
        "image/tiff" to "tif",
    )

    private val ID = Regex("^[0-9A-Za-z]{1,64}$")

    private fun enc(s: String): String = URLEncoder.encode(s, "UTF-8").replace("+", "%20")
}
