package dev.pinohub.hub.display

import android.content.pm.ActivityInfo

/**
 * The way up the extra screen is held in: the setting under "拡張画面" (development/display.md). It is kept as a word, and
 * the screen turns it into what Android is asked for when it opens.
 *
 *   device     follows the device's own setting (its auto-rotate switch)
 *   auto       follows how the device is held, whatever its auto-rotate switch says
 *   portrait   tall, whichever end is up
 *   landscape  wide, whichever end is up
 */
object DisplayOrientation {
    const val DEVICE = "device"
    const val AUTO = "auto"
    const val PORTRAIT = "portrait"
    const val LANDSCAPE = "landscape"

    val ALL = listOf(DEVICE, AUTO, PORTRAIT, LANDSCAPE)

    /** [value] when it is one of [ALL]; the device's own setting otherwise. */
    fun clean(value: String?): String = if (value != null && value in ALL) value else DEVICE

    /** What `Activity.requestedOrientation` takes for [value]. */
    fun requested(value: String?): Int = when (clean(value)) {
        AUTO -> ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR
        PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
        LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        else -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
}
