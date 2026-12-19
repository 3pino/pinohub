package dev.pinohub.hub.display

/**
 * What the user chooses for the extra screen's picture in the dialog (the PC reads the same two words when it starts:
 * `src/display/options.rs`). What is not one of the choices is the first one.
 */
object DisplayChoices {
    /** The size of the picture: the percent of the device's screen. */
    val SCALES = listOf(100, 75, 50)

    /** Pictures per second, at most. */
    val RATES = listOf(60, 30)

    fun scale(value: Int): Int = if (value in SCALES) value else SCALES.first()

    fun fps(value: Int): Int = if (value in RATES) value else RATES.first()
}
