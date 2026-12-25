package dev.pinohub.hub.copy

import org.junit.Assert.assertTrue
import org.junit.Test

class CopyReaderTest {
    @Test
    fun focusWindowStaysVisibleToInput() {
        // Android 12+ never gives input focus to a window with alpha 0, and then no copy is read
        assertTrue(CopyReader.windowParams().alpha > 0f)
    }
}
