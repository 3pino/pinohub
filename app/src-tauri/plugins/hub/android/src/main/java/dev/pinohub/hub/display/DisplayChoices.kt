package dev.pinohub.hub.display

/** The PC reads the same two words when it starts: `src/display/options.rs`. */
object DisplayChoices {
    /** The size of the picture: the percent of the device's screen. */
    val SCALES = listOf(100, 75, 50)

    /** The Hz of the extra screen: of the PC's monitor, the pictures a second at most, and this device's screen. */
    val RATES = listOf(120, 60)
    const val FAST = 120

    fun scale(value: Int): Int = if (value in SCALES) value else SCALES.first()

    fun hz(value: Int): Int = if (value in RATES) value else 0
}
