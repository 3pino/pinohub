package dev.pinohub.hub.display

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.view.Surface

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
        val index = codec.dequeueInputBuffer(INPUT_WAIT_US)
        // No free buffer: the decoder is behind. Dropping this picture shows a smear until the next key frame,
        // but waiting makes the whole screen late.
        if (index < 0) return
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
                    if (picture && !drawn) {
                        drawn = true
                        onFirstPicture()
                    }
                }
            } catch (_: Exception) {
                break
            }
        }
    }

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
        const val MIME = "video/avc"
        const val MAX_INPUT = 4 * 1024 * 1024
        const val INPUT_WAIT_US = 20_000L
        const val OUTPUT_WAIT_US = 10_000L
    }
}
