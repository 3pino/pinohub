package dev.pinohub.hub.display

import kotlin.math.abs

/**
 * The times of the pictures, while the PC measures (development/display.md): kept from the picture's arrival until
 * the screen has shown it, then given to [send] as REPORT. Called from the reader, the decoder's threads.
 */
class PictureRecords(private val send: (ByteArray) -> Unit) {
    private val waiting = LinkedHashMap<Long, DisplayProtocol.PictureTimes>()
    private var generation = 0

    /** The number that the records of the pictures from now on carry. What is there goes first, with its own. */
    @Synchronized
    fun begin(next: Int) {
        flush(System.nanoTime(), all = true)
        generation = next
    }

    @Synchronized
    fun fed(presentationUs: Long, seq: Int, receivedNs: Long, queuedNs: Long) {
        waiting[presentationUs] = DisplayProtocol.PictureTimes(seq, receivedNs).also { it.queuedNs = queuedNs }
    }

    @Synchronized
    fun output(presentationUs: Long, nowNs: Long, held: Int) {
        val picture = waiting[presentationUs] ?: return
        picture.outputNs = nowNs
        picture.held = held
    }

    /**
     * [renderedNs]: when Android says the picture was shown. Some devices say only the time it was asked for, which
     * is when it came out of the decoder ([output]): that tells nothing and is left out.
     */
    @Synchronized
    fun rendered(presentationUs: Long, renderedNs: Long) {
        val picture = waiting[presentationUs] ?: return
        // The same microsecond: what was asked for can come back cut to it
        if (abs(renderedNs - picture.outputNs) >= 1_000) picture.renderedNs = renderedNs
    }

    /**
     * Sends what is done: shown, or out of the decoder for [LATE_NS] (Android does not tell of every picture it
     * shows). Everything when [all].
     */
    @Synchronized
    fun flush(nowNs: Long, all: Boolean) {
        val done = ArrayList<DisplayProtocol.PictureTimes>()
        val rest = waiting.values.iterator()
        while (rest.hasNext()) {
            val p = rest.next()
            if (all || p.renderedNs > 0 || (p.outputNs > 0 && nowNs - p.outputNs > LATE_NS)) {
                done.add(p)
                rest.remove()
            }
        }
        // A frame from a device is small: the PC takes at most 64 KB of one
        for (part in done.chunked(PER_REPORT)) send(DisplayProtocol.picturesReport(generation, part))
    }

    private companion object {
        const val LATE_NS = 500_000_000L
        const val PER_REPORT = 500
    }
}

/** How fast the BULK frames came: the bytes after the first one, over the time from the first to the last. */
class BulkMeter {
    private var bytes = 0L
    private var firstNs = 0L

    /** The report when [payload] is the last one. */
    fun take(payload: ByteArray, nowNs: Long): ByteArray? {
        if (firstNs == 0L) firstNs = nowNs else bytes += payload.size + 5L
        if (payload.firstOrNull() != 1.toByte()) return null
        val report = DisplayProtocol.bulkReport(bytes, firstNs, nowNs)
        bytes = 0
        firstNs = 0
        return report
    }
}
