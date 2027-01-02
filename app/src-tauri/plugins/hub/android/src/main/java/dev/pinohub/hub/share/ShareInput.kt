package dev.pinohub.hub.share

/**
 * The HID reports of the virtual mouse and keyboards for what the source sends (development/share.md). The
 * source's layout decides which keyboard types: Android gives each its own layout, so switching needs nothing
 * to be made again.
 */
class ShareInput {
    enum class Device { MOUSE, KEYS_JIS, KEYS_US }

    data class Report(val device: Device, val bytes: List<Byte>)

    private var jis = false
    private var modifiers = 0
    private val keys = LinkedHashSet<Int>()
    private var buttons = 0

    // What is left of the motions and the wheels: reports take whole numbers and whole notches
    private var restX = 0.0
    private var restY = 0.0
    private var restWheel = 0
    private var restPan = 0

    /** A button is down: the cursor at the edge is a drag, not a way back. */
    val dragging: Boolean get() = buttons != 0

    fun line(line: String): List<Report> {
        val words = line.split(' ')
        return when (words[0]) {
            "layout" -> layout(words.getOrNull(1) == "jis")
            "key" -> key(words) ?: emptyList()
            "btn" -> button(words) ?: emptyList()
            "move" -> move(words) ?: emptyList()
            "wheel" -> wheel(words) ?: emptyList()
            "enter" -> enter(words.getOrNull(1))
            "leave" -> release()
            else -> emptyList()
        }
    }

    private fun layout(jis: Boolean): List<Report> {
        if (jis == this.jis) return emptyList()
        // What is held stays with the keyboard it went to
        val released = releaseKeys()
        this.jis = jis
        return released
    }

    private fun key(words: List<String>): List<Report>? {
        val code = words.getOrNull(1)?.toIntOrNull() ?: return null
        val down = words.getOrNull(2) == "1"
        val modifier = MODIFIERS.indexOf(code)
        if (modifier >= 0) {
            modifiers = if (down) modifiers or (1 shl modifier) else modifiers and (1 shl modifier).inv()
        } else {
            val usage = USAGES[code] ?: return null
            if (down) keys.add(usage) else keys.remove(usage)
        }
        return listOf(keyboard())
    }

    private fun keyboard(): Report {
        val bytes = ByteArray(8)
        bytes[0] = modifiers.toByte()
        keys.take(6).forEachIndexed { i, usage -> bytes[2 + i] = usage.toByte() }
        return Report(if (jis) Device.KEYS_JIS else Device.KEYS_US, bytes.toList())
    }

    private fun button(words: List<String>): List<Report>? {
        // BTN_LEFT, BTN_RIGHT, BTN_MIDDLE, BTN_SIDE, BTN_EXTRA: the HID buttons in this order
        val bit = (words.getOrNull(1)?.toIntOrNull() ?: return null) - 272
        if (bit !in 0..4) return null
        buttons = if (words.getOrNull(2) == "1") buttons or (1 shl bit) else buttons and (1 shl bit).inv()
        return listOf(mouse())
    }

    private fun move(words: List<String>): List<Report>? {
        val dx = words.getOrNull(1)?.toDoubleOrNull()?.takeIf { it.isFinite() } ?: return null
        val dy = words.getOrNull(2)?.toDoubleOrNull()?.takeIf { it.isFinite() } ?: return null
        restX += dx.coerceIn(-MOST, MOST)
        restY += dy.coerceIn(-MOST, MOST)
        val x = restX.toInt()
        val y = restY.toInt()
        restX -= x
        restY -= y
        return if (x == 0 && y == 0) emptyList() else listOf(mouse(x, y))
    }

    private fun wheel(words: List<String>): List<Report>? {
        val axis = words.getOrNull(1)?.toIntOrNull() ?: return null
        val v120 = (words.getOrNull(2)?.toIntOrNull() ?: return null).coerceIn(-12000, 12000)
        return when (axis) {
            0 -> {
                restWheel += v120
                val notches = restWheel / 120
                restWheel -= notches * 120
                // Down is positive for the source and negative for a HID wheel
                if (notches == 0) emptyList() else listOf(mouse(wheel = -notches))
            }
            1 -> {
                restPan += v120
                val notches = restPan / 120
                restPan -= notches * 120
                if (notches == 0) emptyList() else listOf(mouse(pan = notches))
            }
            else -> null
        }
    }

    private fun mouse(x: Int = 0, y: Int = 0, wheel: Int = 0, pan: Int = 0): Report {
        val bytes = listOf(
            buttons,
            x and 0xFF, x shr 8 and 0xFF,
            y and 0xFF, y shr 8 and 0xFF,
            wheel.coerceIn(-127, 127), pan.coerceIn(-127, 127),
        ).map { it.toByte() }
        return Report(Device.MOUSE, bytes)
    }

    /**
     * Puts the cursor just inside the edge [side] of the screen. A mouse has no absolute position: it is pushed
     * far against the edge, then a little back, which leaves the strip (one pixel wide) that watches for the way
     * back. The little is much less than the way it takes: Android speeds up two moves which come at once.
     */
    private fun enter(side: String?): List<Report> {
        restX = 0.0
        restY = 0.0
        val far = 32767
        val (toward, back) = when (side) {
            "left" -> (-far to 0) to (INWARD to 0)
            "right" -> (far to 0) to (-INWARD to 0)
            "top" -> (0 to -far) to (0 to INWARD)
            "bottom" -> (0 to far) to (0 to -INWARD)
            else -> return emptyList()
        }
        return listOf(mouse(toward.first, toward.second), mouse(back.first, back.second))
    }

    private fun releaseKeys(): List<Report> {
        if (modifiers == 0 && keys.isEmpty()) return emptyList()
        modifiers = 0
        keys.clear()
        return listOf(keyboard())
    }

    /** Lifts everything which is held. */
    fun release(): List<Report> {
        val lifted = if (buttons == 0) emptyList() else {
            buttons = 0
            listOf(mouse())
        }
        return releaseKeys() + lifted
    }

    private companion object {
        const val INWARD = 8
        const val MOST = 32767.0

        /** Linux key codes of the modifiers, in the order of the bits of a HID report. */
        val MODIFIERS = listOf(29, 42, 56, 125, 97, 54, 100, 126)

        /** HID usages (keyboard page) by Linux key code: the kernel turns them back into the same codes. */
        val USAGES: Map<Int, Int> = buildMap {
            // A to Z
            listOf(30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45, 21, 44)
                .forEachIndexed { i, code -> put(code, 0x04 + i) }
            // 1 to 9, 0
            for (i in 0..9) put(2 + i, 0x1E + i)
            putAll(
                mapOf(
                    28 to 0x28, 1 to 0x29, 14 to 0x2A, 15 to 0x2B, 57 to 0x2C, 12 to 0x2D, 13 to 0x2E,
                    26 to 0x2F, 27 to 0x30, 43 to 0x31, 39 to 0x33, 40 to 0x34, 41 to 0x35, 51 to 0x36,
                    52 to 0x37, 53 to 0x38, 58 to 0x39,
                    87 to 0x44, 88 to 0x45, 99 to 0x46, 70 to 0x47, 119 to 0x48, 110 to 0x49, 102 to 0x4A,
                    104 to 0x4B, 111 to 0x4C, 107 to 0x4D, 109 to 0x4E, 106 to 0x4F, 105 to 0x50, 108 to 0x51,
                    103 to 0x52,
                    69 to 0x53, 98 to 0x54, 55 to 0x55, 74 to 0x56, 78 to 0x57, 96 to 0x58,
                    79 to 0x59, 80 to 0x5A, 81 to 0x5B, 75 to 0x5C, 76 to 0x5D, 77 to 0x5E, 71 to 0x5F,
                    72 to 0x60, 73 to 0x61, 82 to 0x62, 83 to 0x63,
                    86 to 0x64, 127 to 0x65, 117 to 0x67, 113 to 0x7F, 115 to 0x80, 114 to 0x81, 121 to 0x85,
                    // The Japanese keys: ろ, カタカナひらがな, ¥, 変換, 無変換
                    89 to 0x87, 93 to 0x88, 124 to 0x89, 92 to 0x8A, 94 to 0x8B,
                    122 to 0x90, 123 to 0x91, 90 to 0x92, 91 to 0x93, 85 to 0x94,
                ),
            )
            // F1 to F10, F13 to F24
            for (i in 0..9) put(59 + i, 0x3A + i)
            for (i in 0..11) put(183 + i, 0x68 + i)
        }
    }
}
