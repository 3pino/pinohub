package dev.pinohub.hub.display

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.view.Surface
import dev.pinohub.hub.AppLog
import java.util.concurrent.atomic.AtomicInteger

/**
 * An H.264 decoder that draws on [surface] as soon as a picture is ready (no waiting for the picture's time:
 * the extra screen is worth more when it is quick). [feed] takes one access unit; a second thread hands the
 * decoded pictures to the surface. [onFirstPicture] is called (on the thread that hands them over) once the first
 * picture has been drawn.
 */
class VideoDecoder(surface: Surface, width: Int, height: Int, private val onFirstPicture: () -> Unit = {}) {
    private val codec: MediaCodec = MediaCodec.createDecoderByType(MIME)
    @Volatile private var running = true
    private val drain: Thread
    private val made = System.nanoTime()

    // For the log: what came, what had to wait for the decoder, what was dropped, what was drawn
    private val fed = AtomicInteger()
    private val waited = AtomicInteger()
    private val dropped = AtomicInteger()
    private val drawnCount = AtomicInteger()
    @Volatile private var firstMs = -1L

    init {
        val format = MediaFormat.createVideoFormat(MIME, width, height)
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, MAX_INPUT)
        format.setInteger(MediaFormat.KEY_PRIORITY, 0)
        if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        codec.configure(format, surface, null, 0)
        codec.start()
        drain = Thread({ drainLoop() }, "display-decode")
        drain.start()
    }

    fun feed(accessUnit: ByteArray, presentationUs: Long) {
        if (!running) return
        var index = codec.dequeueInputBuffer(INPUT_WAIT_US)
        // No free buffer: the decoder is behind, and this waits for it. A dropped picture would leave the screen
        // broken until the next key frame, which a still screen never sends; while this waits, the PC takes
        // fewer pictures. Only a decoder that takes nothing for long gets one dropped.
        if (index < 0) {
            waited.incrementAndGet()
            var tries = 1
            while (index < 0 && running && tries++ < INPUT_TRIES) index = codec.dequeueInputBuffer(INPUT_WAIT_US)
        }
        if (index < 0) {
            dropped.incrementAndGet()
            return
        }
        fed.incrementAndGet()
        val buffer = codec.getInputBuffer(index) ?: return
        buffer.clear()
        if (accessUnit.size > buffer.capacity()) {
            codec.queueInputBuffer(index, 0, 0, presentationUs, 0)
            return
        }
        buffer.put(accessUnit)
        codec.queueInputBuffer(index, 0, accessUnit.size, presentationUs, 0)
    }

    private fun drainLoop() {
        val info = MediaCodec.BufferInfo()
        var drawn = false
        while (running) {
            try {
                val index = codec.dequeueOutputBuffer(info, OUTPUT_WAIT_US)
                if (index >= 0) {
                    // Only a buffer that holds a picture is one (the end of the stream has none)
                    val picture = info.size != 0
                    codec.releaseOutputBuffer(index, true)
                    if (picture) drawnCount.incrementAndGet()
                    if (picture && !drawn) {
                        drawn = true
                        firstMs = (System.nanoTime() - made) / 1_000_000
                        onFirstPicture()
                    }
                }
            } catch (e: Exception) {
                if (running) AppLog.w(TAG, "the decoder stopped: ${e.javaClass.simpleName}: ${e.message}")
                break
            }
        }
    }

    /** For the log: `120 fed, 3 waited, 0 dropped, 118 drawn, the first after 850 ms`. */
    fun stats(): String =
        "${fed.get()} fed, ${waited.get()} waited, ${dropped.get()} dropped, ${drawnCount.get()} drawn, " +
            if (firstMs >= 0) "the first after $firstMs ms" else "none drawn"

    fun close() {
        if (!running) return
        running = false
        try {
            drain.join(500)
        } catch (_: InterruptedException) {
        }
        try {
            codec.stop()
        } catch (_: Exception) {
        }
        try {
            codec.release()
        } catch (_: Exception) {
        }
    }

    private companion object {
        const val TAG = "VideoDecoder"
        const val MIME = "video/avc"
        const val MAX_INPUT = 4 * 1024 * 1024
        const val INPUT_WAIT_US = 20_000L
        /** A second in all. */
        const val INPUT_TRIES = 50
        const val OUTPUT_WAIT_US = 10_000L
    }
}
