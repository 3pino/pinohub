package dev.pinohub.hub.display

import java.util.Locale
import kotlin.math.roundToInt

/**
 * What the logs say of the screen's input, so that a pen that does not reach the PC shows where it stops: what came to
 * the window (the kind, the tool, the device that made it) and what was told to the PC. The first of each kind that
 * came is a line of its own, the counts follow ([counts]).
 */
class InputTrace {
    private val came = LinkedHashMap<String, Int>()
    private val told = LinkedHashMap<String, Int>()
    private var changed = false

    /** What an event says of one of its pointers. */
    class Seen(
        /** "down", "hover", "cancel" (Android took the gesture back) or "canceled" (a pointer it says was not meant). */
        val kind: String,
        /** The `MotionEvent.TOOL_TYPE_*`. */
        val tool: Int,
        val device: String,
        /** The `InputDevice.SOURCE_*` bits. */
        val source: Int,
        val x: Float,
        val y: Float,
        val pressure: Float,
        /** The `MotionEvent.BUTTON_*` bits. */
        val buttons: Int,
    )

    /** An event came to the window; the line to log when it is the first of its kind. */
    @Synchronized
    fun came(seen: Seen): String? {
        val key = "${tool(seen.tool)} ${seen.kind}"
        val before = came[key] ?: 0
        came[key] = before + 1
        changed = true
        if (before > 0) return null
        return "input: the first $key, of ${seen.device} (source 0x${Integer.toHexString(seen.source)}) at " +
            "${seen.x.roundToInt()},${seen.y.roundToInt()}, pressure ${String.format(Locale.ROOT, "%.2f", seen.pressure)}" +
            ", buttons ${seen.buttons}"
    }

    /** A frame of input went to the PC: the pen or a finger, and what of it. */
    @Synchronized
    fun told(what: String) {
        told[what] = (told[what] ?: 0) + 1
        changed = true
    }

    /** The counts so far, or null when nothing came or went since they were told last. */
    @Synchronized
    fun counts(): String? {
        if (!changed) return null
        changed = false
        fun list(counts: Map<String, Int>) =
            counts.entries.joinToString(", ") { "${it.key} ${it.value}" }.ifEmpty { "nothing" }
        return "input so far: ${list(came)}; told the PC: ${list(told)}"
    }

    /** What a frame for the PC is, when it is input (`PEN`, `TOUCH`); null for the rest. */
    fun frame(frame: ByteArray): String? {
        // [type, length: u32, payload]; the payload of both starts with the action
        if (frame.size < 6) return null
        val action = frame[5].toInt()
        return when (frame[0].toInt()) {
            DisplayProtocol.PEN -> "pen ${PEN.getOrElse(action) { "?" }}"
            DisplayProtocol.TOUCH -> "touch ${TOUCH.getOrElse(action) { "?" }}"
            else -> null
        }
    }

    private fun tool(tool: Int) = TOOLS.getOrElse(tool) { "tool $tool" }

    private companion object {
        /** By `MotionEvent.TOOL_TYPE_*`. */
        val TOOLS = listOf("unknown", "finger", "stylus", "mouse", "eraser", "palm")

        /** By the actions of `DisplayProtocol`. */
        val PEN = listOf("down", "move", "up", "cancel", "hover", "leave")
        val TOUCH = listOf("down", "move", "up", "cancel")
    }
}
