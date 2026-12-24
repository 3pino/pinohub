package dev.pinohub.hub.display

import java.io.DataInputStream
import java.io.EOFException
import java.io.IOException
import java.io.OutputStream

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
 *                              screen is hidden)
 *   device -> PC  VISIBILITY   [visible: u8] (another app came in front of the screen, or it is shown again)
 *   PC -> device  VIDEO        one H.264 access unit (Annex B, starts with an access unit delimiter)
 *   device -> PC  TOUCH        [action: u8, pointer: u8, x: u16, y: u16] (x, y: 0..65535 over the picture)
 *   both ways     PING         (no payload) every 2 seconds. A cable that broke can leave a connection that never says
 *                              it ended; the end that hears nothing for a few seconds ends it.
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

    private const val KEEPS_HIDDEN = 1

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

    class Config(val width: Int, val height: Int, val fps: Int, val keepsHidden: Boolean)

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

    fun hello(landscape: Boolean): ByteArray = frame(HELLO, byteArrayOf(VERSION.toByte(), flag(landscape)))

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
        // A PC of before says nothing: it ends the use when the screen is hidden, as before
        val keepsHidden = payload.size > 6 && (payload[6].toInt() and KEEPS_HIDDEN) != 0
        return Config(width, height, if (fps == 0) 60 else fps, keepsHidden)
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
