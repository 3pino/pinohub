package dev.pinohub.hub.display

/**
 * What the user chooses for the extra screen's picture in the dialog (the PC reads the same two words when it starts:
 * `src/display/options.rs`).
 */
object DisplayChoices {
    /** The size of the picture: the percent of the device's screen. */
    val SCALES = listOf(100, 75, 50)

    /** The Hz of the extra screen: of the PC's monitor, the pictures a second at most, and this device's screen. */
    val RATES = listOf(120, 60)
    const val FAST = 120

    fun scale(value: Int): Int = if (value in SCALES) value else SCALES.first()

    /**
     * The Hz the user chose, 0 for none: [hz], or what the key of before says ([fps], the pictures a second: 60 was
     * written whether or not it was chosen, so only 30 says what was wanted, the lighter choice).
     */
    fun hz(hz: Int, fps: Int): Int = when {
        hz in RATES -> hz
        fps == 30 -> 60
        else -> 0
    }
}
