package dev.pinohub.hub.display

import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.io.OutputStream
import java.nio.ByteBuffer
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.roundToInt
import kotlin.math.sin

/**
 * The wire format between a PC and this device while the device is the PC's extra screen (development/display.md).
 * The PC listens on 127.0.0.1 and `adb reverse` makes that port reachable here, so it all goes over USB.
 *
 * A frame is `type: u8, length: u32 (big endian), payload`.
 *
 *   device -> PC  HELLO        [version, landscape: u8] (landscape: 1 when the screen is wider than it is tall)
 *   device -> PC  ORIENTATION  [landscape: u8] (the screen turned; the PC makes its monitor that shape)
 *   PC -> device  CONFIG       [version, width: u16, height: u16, fps: u8, flags: u8] (again when the monitor turned,
 *                              and when a hidden screen is shown again; flags bit 0: the PC keeps the use while the
 *                              screen is hidden; bit 1: the PC takes the pen as PEN)
 *   device -> PC  VISIBILITY   [visible: u8] (another app came in front of the screen, or it is shown again)
 *   PC -> device  VIDEO        one H.264 access unit (Annex B, starts with an access unit delimiter)
 *   device -> PC  TOUCH        [action: u8, pointer: u8, x: u16, y: u16] (x, y: 0..65535 over the picture)
 *   device -> PC  PEN          [action: u8, tool: u8, buttons: u8, x: u16, y: u16, pressure: u16, tiltX: i8,
 *                              tiltY: i8] (only to a PC that takes it; see [PenAndFingers] for the fingers)
 *   both ways     PING         (no payload) every 2 seconds. A cable that broke can leave a connection that never says
 *                              it ended; the end that hears nothing for a few seconds ends it.
 *   device -> PC  INFO         (UTF-8) facts about this device, for the PC's log
 *
 * The measurement that a beta takes (a PC asks for it only of a device whose HELLO says it can):
 *
 *   PC -> device  SYNC         [sent: u64] a question for the time, answered by PONG [sent, got: u64, answered: u64]
 *                              (this device's System.nanoTime)
 *   PC -> device  MEASURE      [1, flags, generation] what to do from the next CONFIG on; [2, x: u16, y: u16] send a
 *                              tap at that place
 *   PC -> device  BULK         [last: u8, filler] taken and timed, to see how fast the line is
 *   device -> PC  REPORT       [1, generation, count: u16, records of the pictures] or [2, bytes, first, last] of BULK
 *   device -> PC  TOUCH        while measured, after the position: [event: u64, sent: u64, tool: u8, pressure: u16,
 *                              tilt: u16, flags: u8]
 */
object DisplayProtocol {
    const val VERSION = 3

    const val HELLO = 16
    const val CONFIG = 1
    const val VIDEO = 2
    const val TOUCH = 17
    const val ORIENTATION = 18
    const val PING = 19
    const val VISIBILITY = 20
    const val INFO = 21
    const val REPORT = 22
    const val PONG = 23
    const val SYNC = 24
    const val MEASURE = 25
    const val BULK = 26
    const val PEN = 27

    private const val KEEPS_HIDDEN = 1
    private const val TAKES_PEN = 2

    const val PEN_DOWN = 0
    const val PEN_MOVE = 1
    const val PEN_UP = 2
    const val PEN_CANCEL = 3

    /** Near the screen, not on it. */
    const val PEN_HOVER = 4

    /** Out of the screen's reach. */
    const val PEN_LEAVE = 5

    /**
     * What the screen says of the pen. [x] and [y]: 0..65535 over the picture; [pressure] 0..1; [tilt] from upright
     * and [orientation] (where the tip points: 0 up the screen, positive clockwise) in radians.
     */
    data class PenSample(
        val x: Int,
        val y: Int,
        val pressure: Float = 0f,
        val tilt: Float = 0f,
        val orientation: Float = 0f,
        /** The other end of the pen (or what the device takes as that). */
        val eraser: Boolean = false,
        /** The side buttons. */
        val button: Boolean = false,
        val button2: Boolean = false,
    )

    /** The tool of a tap that the measurement asked for. */
    const val TOOL_TAP = 255

    /** What the PC asks in MEASURE: how to do from the next CONFIG on, or a tap. */
    sealed class Measure {
        data class Tune(val flags: Int, val generation: Int) : Measure() {
            val measuring get() = flags and 1 != 0
            val maxRefresh get() = flags and 4 != 0
            val alternateUnbuffered get() = flags and 8 != 0
        }

        data class Tap(val x: Int, val y: Int) : Measure()
    }

    /** The times of one picture, for REPORT. */
    class PictureTimes(val seq: Int, val receivedNs: Long) {
        var queuedNs = 0L
        var outputNs = 0L
        var renderedNs = 0L

        /** The pictures that were in the decoder when it gave this one back. */
        var held = 0
    }

    /** How often a ping is sent, and how long the PC may say nothing before the connection is taken as gone. */
    const val PING_EVERY_MS = 2_000L
    const val SILENCE_MS = 8_000

    const val TOUCH_DOWN = 0
    const val TOUCH_MOVE = 1
    const val TOUCH_UP = 2
    const val TOUCH_CANCEL = 3

    /** A frame from the PC is never larger than this (a key frame of a high bitrate is a few hundred KB). */
    const val MAX_PAYLOAD = 16 * 1024 * 1024

    class Frame(val type: Int, val payload: ByteArray)

    class Config(val width: Int, val height: Int, val fps: Int, val keepsHidden: Boolean, val takesPen: Boolean)

    fun frame(type: Int, payload: ByteArray): ByteArray {
        val out = ByteArray(5 + payload.size)
        out[0] = type.toByte()
        out[1] = (payload.size ushr 24).toByte()
        out[2] = (payload.size ushr 16).toByte()
        out[3] = (payload.size ushr 8).toByte()
        out[4] = payload.size.toByte()
        System.arraycopy(payload, 0, out, 5, payload.size)
        return out
    }

    /** The last byte: this device can be measured. */
    fun hello(landscape: Boolean): ByteArray = frame(HELLO, byteArrayOf(VERSION.toByte(), flag(landscape), 1))

    fun info(text: String): ByteArray = frame(INFO, text.toByteArray(Charsets.UTF_8))

    /** The answer to SYNC: what it carried (the PC's time), when it came and when it is answered. */
    fun pong(sent: ByteArray, gotNs: Long, answeredNs: Long): ByteArray =
        frame(PONG, ByteBuffer.allocate(24).put(sent, 0, 8).putLong(gotNs).putLong(answeredNs).array())

    fun parseMeasure(payload: ByteArray): Measure? {
        val command = payload.getOrNull(0)?.toInt() ?: return null
        return when {
            command == 1 && payload.size >= 3 -> Measure.Tune(payload[1].toInt() and 0xff, payload[2].toInt() and 0xff)
            command == 2 && payload.size >= 5 -> {
                val buffer = ByteBuffer.wrap(payload, 1, 4)
                Measure.Tap(buffer.short.toInt() and 0xffff, buffer.short.toInt() and 0xffff)
            }
            else -> null
        }
    }

    fun picturesReport(generation: Int, pictures: List<PictureTimes>): ByteArray {
        val buffer = ByteBuffer.allocate(4 + pictures.size * 37)
        buffer.put(1).put(generation.toByte()).putShort(pictures.size.toShort())
        for (p in pictures) {
            buffer.putInt(p.seq).putLong(p.receivedNs).putLong(p.queuedNs).putLong(p.outputNs).putLong(p.renderedNs)
            buffer.put(p.held.coerceIn(0, 255).toByte())
        }
        return frame(REPORT, buffer.array())
    }

    fun bulkReport(bytes: Long, firstNs: Long, lastNs: Long): ByteArray =
        frame(REPORT, ByteBuffer.allocate(25).put(2).putLong(bytes).putLong(firstNs).putLong(lastNs).array())

    /** A touch with what the measurement wants to know of it. [pressure] 0..1, [tilt] in radians. */
    fun measuredTouch(
        action: Int,
        pointer: Int,
        x: Int,
        y: Int,
        eventNs: Long,
        sentNs: Long,
        tool: Int,
        pressure: Float,
        tilt: Float,
        unbuffered: Boolean,
    ): ByteArray {
        val buffer = ByteBuffer.allocate(28)
        buffer.put(action.toByte()).put(pointer.coerceIn(0, 255).toByte()).putShort(x.toShort()).putShort(y.toShort())
        buffer.putLong(eventNs).putLong(sentNs).put(tool.toByte())
        buffer.putShort(Math.round(pressure.coerceIn(0f, 1f) * 65535f).toShort())
        buffer.putShort(Math.round(tilt.coerceIn(0f, 6.5f) * 10_000f).toShort())
        buffer.put(flag(unbuffered))
        return frame(TOUCH, buffer.array())
    }

    fun orientation(landscape: Boolean): ByteArray = frame(ORIENTATION, byteArrayOf(flag(landscape)))

    fun ping(): ByteArray = frame(PING, ByteArray(0))

    fun visibility(visible: Boolean): ByteArray = frame(VISIBILITY, byteArrayOf(flag(visible)))

    private fun flag(on: Boolean): Byte = if (on) 1 else 0

    fun touch(action: Int, pointer: Int, x: Int, y: Int): ByteArray {
        val payload = byteArrayOf(
            action.toByte(),
            pointer.coerceIn(0, 255).toByte(),
            (x ushr 8).toByte(),
            x.toByte(),
            (y ushr 8).toByte(),
            y.toByte(),
        )
        return frame(TOUCH, payload)
    }

    /** The tilt as degrees to the right and to the user, -90..90. A pen leans away from where its tip points. */
    fun tilts(tilt: Float, orientation: Float): Pair<Int, Int> {
        // Short of lying flat, where the direction of a side that is almost nothing would be all of it
        val off = tilt.coerceIn(0f, 1.55f)
        val lean = sin(off)
        val up = cos(off)
        fun degrees(side: Float) = Math.toDegrees(atan2(side, up).toDouble()).roundToInt().coerceIn(-90, 90)
        return degrees(-lean * sin(orientation)) to degrees(lean * cos(orientation))
    }

    /** The pen at [action] (PEN_DOWN..PEN_LEAVE). Only a pen that is on the screen presses. */
    fun pen(action: Int, sample: PenSample): ByteArray {
        val pressed = action == PEN_DOWN || action == PEN_MOVE
        val pressure = if (pressed) Math.round(sample.pressure.coerceIn(0f, 1f) * 65535f) else 0
        val (tiltX, tiltY) = tilts(sample.tilt, sample.orientation)
        val buttons = (if (sample.button) 1 else 0) or (if (sample.button2) 2 else 0)
        val buffer = ByteBuffer.allocate(11)
        buffer.put(action.toByte()).put(flag(sample.eraser)).put(buttons.toByte())
        buffer.putShort(sample.x.toShort()).putShort(sample.y.toShort()).putShort(pressure.toShort())
        buffer.put(tiltX.toByte()).put(tiltY.toByte())
        return frame(PEN, buffer.array())
    }

    /** A position inside a view of [size] pixels as 0..65535 (a touch that slides out of the view stays on its edge). */
    fun normalize(position: Float, size: Int): Int {
        if (size <= 0) return 0
        val unit = (position / size).coerceIn(0f, 1f)
        return Math.round(unit * 65535f)
    }

    /** The next frame, or null at the end of the stream. */
    fun read(input: DataInputStream): Frame? {
        val type = input.read()
        if (type < 0) return null
        val length = try {
            input.readInt()
        } catch (e: EOFException) {
            return null
        }
        if (length < 0 || length > MAX_PAYLOAD) throw IOException("bad frame length $length")
        val payload = ByteArray(length)
        try {
            input.readFully(payload)
        } catch (e: EOFException) {
            return null
        }
        return Frame(type, payload)
    }

    fun write(out: OutputStream, bytes: ByteArray) {
        out.write(bytes)
        out.flush()
    }

    /** What CONFIG says; null for an unknown version or a payload that is too short. */
    fun parseConfig(payload: ByteArray): Config? {
        if (payload.size < 6 || (payload[0].toInt() and 0xff) != VERSION) return null
        val width = ((payload[1].toInt() and 0xff) shl 8) or (payload[2].toInt() and 0xff)
        val height = ((payload[3].toInt() and 0xff) shl 8) or (payload[4].toInt() and 0xff)
        val fps = payload[5].toInt() and 0xff
        if (width <= 0 || height <= 0) return null
        // A PC of before says nothing: it ends the use when the screen is hidden, and takes the pen as a finger,
        // as before
        val flags = if (payload.size > 6) payload[6].toInt() else 0
        val keepsHidden = (flags and KEEPS_HIDDEN) != 0
        return Config(width, height, if (fps == 0) 60 else fps, keepsHidden, (flags and TAKES_PEN) != 0)
    }

    /** The NAL unit types in an Annex B access unit, in order. */
    fun nalTypes(data: ByteArray): List<Int> {
        val types = ArrayList<Int>()
        var i = 0
        while (i + 3 < data.size) {
            if (data[i].toInt() == 0 && data[i + 1].toInt() == 0 && data[i + 2].toInt() == 1) {
                types.add(data[i + 3].toInt() and 0x1f)
                i += 3
            } else {
                i++
            }
        }
        return types
    }

    /** A picture the decoder can start from: it holds an IDR slice (type 5). */
    fun isKeyFrame(data: ByteArray): Boolean = nalTypes(data).contains(5)
}
