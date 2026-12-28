package dev.pinohub.hub.display

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import dev.pinohub.hub.AppLog
import java.util.concurrent.atomic.AtomicInteger

/**
 * An H.264 decoder that draws on [surface] as soon as a picture is ready (no waiting for the picture's time:
 * the extra screen is worth more when it is quick; of pictures that are ready before the screen's next refresh,
 * only the newest is shown). [feed] takes one access unit; a second thread hands the decoded pictures to the
 * surface. [onFirstPicture] is called (on the thread that hands them over) once the first
 * picture has been drawn.
 *
 * [lowLatencyKeys] asks for the chips' own low-latency modes; a decoder that refuses them is made without (one that
 * takes them and then fails is the caller's: [tookKeys], [stuck]). For the measurement, [records] gets the times.
 */
class VideoDecoder(
    surface: Surface,
    width: Int,
    height: Int,
    lowLatencyKeys: Boolean = true,
    private val records: PictureRecords? = null,
    private val onFirstPicture: () -> Unit = {},
) {
    private val codec: MediaCodec = MediaCodec.createDecoderByType(MIME)
    @Volatile private var running = true
    private val drain: Thread
    private val made = System.nanoTime()
    private var renderedThread: HandlerThread? = null

    /** Whether the decoder took the extra low-latency keys. */
    var tookKeys = false
        private set

    // For the log: what came, what had to wait for the decoder, what was dropped, what was drawn
    private val fed = AtomicInteger()
    private val waited = AtomicInteger()
    private val dropped = AtomicInteger()
    private val drawnCount = AtomicInteger()
    @Volatile private var firstMs = -1L

    init {
        fun format(extra: Boolean): MediaFormat {
            val format = MediaFormat.createVideoFormat(MIME, width, height)
            format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, MAX_INPUT)
            format.setInteger(MediaFormat.KEY_PRIORITY, 0)
            if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            if (extra) {
                format.setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
                // A key that a chip does not know is left aside
                for ((key, value) in VENDOR_KEYS) format.setInteger(key, value)
            }
            return format
        }
        val told = records?.let {
            HandlerThread("display-rendered").also { thread ->
                thread.start()
                renderedThread = thread
            }
        }
        fun begin(extra: Boolean) {
            codec.configure(format(extra), surface, null, 0)
            if (records != null && told != null) {
                codec.setOnFrameRenderedListener({ _, presentationUs, nanoTime ->
                    records.rendered(presentationUs, nanoTime)
                }, Handler(told.looper))
            }
            codec.start()
        }
        if (lowLatencyKeys) {
            try {
                begin(true)
                tookKeys = true
            } catch (e: Exception) {
                AppLog.w(TAG, "the decoder refuses the low-latency keys: ${e.javaClass.simpleName}: ${e.message}")
                codec.reset()
            }
        }
        if (!tookKeys) begin(false)
        drain = Thread({ drainLoop() }, "display-decode")
        drain.start()
    }

    /** For the log: the decoder's name, what it says of low latency, and the keys of its maker about it. */
    fun describe(): String {
        val info: MediaCodecInfo = codec.codecInfo
        val lowLatency = if (Build.VERSION.SDK_INT >= 30) {
            info.getCapabilitiesForType(MIME).isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
        } else {
            false
        }
        val keys = if (Build.VERSION.SDK_INT >= 31) {
            codec.supportedVendorParameters.filter { it.contains("latency", ignoreCase = true) }.joinToString()
        } else {
            ""
        }
        return "decoder ${codec.name}, low latency feature $lowLatency, its keys: ${keys.ifEmpty { "none told" }}"
    }

    fun feed(accessUnit: ByteArray, presentationUs: Long, seq: Int = 0, receivedNs: Long = 0) {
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
        // Before the decoder has it: it may give it back at once
        records?.fed(presentationUs, seq, receivedNs, System.nanoTime())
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
                    val out = System.nanoTime()
                    if (picture) records?.output(info.presentationTimeUs, out, fed.get() - drawnCount.get() - 1)
                    if (picture) {
                        // Asked for now: Android leaves out the older of two pictures that are due before one
                        // refresh of the screen. With the picture's own time (`true`), which is far from the
                        // clock's, it shows every one, and a burst stays as a queue that keeps the screen behind
                        codec.releaseOutputBuffer(index, out)
                        drawnCount.incrementAndGet()
                    } else {
                        codec.releaseOutputBuffer(index, false)
                    }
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

    /** It took no picture for long and has not drawn one. */
    val stuck get() = dropped.get() > 0 && drawnCount.get() == 0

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
        renderedThread?.quitSafely()
    }

    private companion object {
        const val TAG = "VideoDecoder"
        const val MIME = "video/avc"
        const val MAX_INPUT = 4 * 1024 * 1024
        const val INPUT_WAIT_US = 20_000L
        /** A second in all. */
        const val INPUT_TRIES = 50
        const val OUTPUT_WAIT_US = 10_000L

        /**
         * The low-latency keys of the chips' makers (Qualcomm, HiSilicon, Exynos, Amlogic, MediaTek), as Moonlight
         * sets them.
         */
        val VENDOR_KEYS = listOf(
            "vdec-lowlatency" to 1,
            "vendor.qti-ext-dec-low-latency.enable" to 1,
            "vendor.qti-ext-dec-picture-order.enable" to 1,
            "vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-req" to 1,
            "vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-rdy" to -1,
            "vendor.rtc-ext-dec-low-latency.enable" to 1,
            "vendor.low-latency.enable" to 1,
        )
    }
}
