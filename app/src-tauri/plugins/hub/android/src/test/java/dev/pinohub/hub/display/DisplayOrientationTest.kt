package dev.pinohub.hub.display

import android.content.pm.ActivityInfo
import org.junit.Assert.assertEquals
import org.junit.Test

class DisplayOrientationTest {
    @Test
    fun anUnknownOrMissingValueIsTheDevicesOwnSetting() {
        assertEquals(DisplayOrientation.DEVICE, DisplayOrientation.clean(null))
        assertEquals(DisplayOrientation.DEVICE, DisplayOrientation.clean(""))
        assertEquals(DisplayOrientation.DEVICE, DisplayOrientation.clean("upside-down"))
        for (value in DisplayOrientation.ALL) assertEquals(value, DisplayOrientation.clean(value))
    }

    @Test
    fun eachChoiceAsksAndroidForItsOwnOrientation() {
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, DisplayOrientation.requested(DisplayOrientation.DEVICE))
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR, DisplayOrientation.requested(DisplayOrientation.AUTO))
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT, DisplayOrientation.requested(DisplayOrientation.PORTRAIT))
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE, DisplayOrientation.requested(DisplayOrientation.LANDSCAPE))
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, DisplayOrientation.requested("nonsense"))
    }
}
