package dev.pinohub.hub.tunnel

import java.io.File
import java.io.RandomAccessFile
import java.text.SimpleDateFormat
import java.time.Instant
import java.util.Date
import java.util.Locale

/**
 * The Go core's last words. When the Go runtime dies (a fatal error, a panic nothing caught), it
 * writes the reason and the goroutines to `CrashReport-pinohub.log` and the process ends with exit
 * code 2, which Android calls EXIT_SELF. The next `Libbox.setup` moves that file to
 * `crash_reports/<time>/go.log` (with `metadata.json`) and starts an empty one, so the file itself
 * is always empty in a running process: the report has to read the folder.
 */
object CrashReports {
    const val MAX_SHOWN = 3
    const val MAX_CHARS = 6_000

    class Entry(val name: String, val crashedAt: String, val text: String)

    /**
     * The archived reports, newest first (at most [max]; the start of each, where the reason is). [mask] is applied
     * before the text is cut: a secret cut in half would not be known.
     */
    fun list(dir: File, max: Int = MAX_SHOWN, maxChars: Int = MAX_CHARS, mask: (String) -> String = { it }): List<Entry> =
        sorted(dir).take(max).map { d ->
            Entry(
                name = d.name,
                crashedAt = crashedAt(File(d, "metadata.json")),
                text = head(File(d, "go.log"), maxChars, mask),
            )
        }

    fun count(dir: File): Int = sorted(dir).size

    /** The report's section, masked; null when there is none. */
    fun render(dir: File, mask: (String) -> String): String? {
        val total = count(dir)
        if (total == 0) return null
        val shown = list(dir, mask = mask)
        val sb = StringBuilder("$total saved (newest ${shown.size} shown)\n")
        for (e in shown) {
            sb.append("--- ${e.name}")
            if (e.crashedAt.isNotEmpty()) sb.append("  crashed at ${e.crashedAt}")
            sb.append('\n').append(e.text).append('\n')
        }
        return sb.toString().trimEnd()
    }

    private fun sorted(dir: File): List<File> =
        dir.listFiles { f -> f.isDirectory }
            ?.sortedWith(compareByDescending<File> { it.lastModified() }.thenByDescending { it.name })
            ?: emptyList()

    /** `crashedAt` of the metadata (RFC 3339, UTC) in local time; the text as it is when it cannot be read. */
    private fun crashedAt(metadata: File): String {
        val raw = runCatching {
            Regex("\"crashedAt\"\\s*:\\s*\"([^\"]+)\"").find(metadata.readText())?.groupValues?.get(1)
        }.getOrNull() ?: return ""
        return runCatching {
            SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).format(Date.from(Instant.parse(raw)))
        }.getOrDefault(raw)
    }

    /** The first [maxChars] of the file (the reason comes first; the long goroutine list after it). */
    private fun head(file: File, maxChars: Int, mask: (String) -> String): String {
        if (!file.exists()) return "(no go.log)"
        return runCatching {
            RandomAccessFile(file, "r").use { raf ->
                val bytes = ByteArray(minOf(raf.length(), maxChars.toLong() * 4).toInt())
                raf.readFully(bytes)
                val text = mask(String(bytes, Charsets.UTF_8))
                if (text.length > maxChars || raf.length() > bytes.size) text.take(maxChars).trimEnd() + "\n(…cut)" else text.trimEnd()
            }
        }.getOrElse { "(read failed: ${it.message})" }.ifEmpty { "(empty)" }
    }
}
