package dev.pinohub.hub

import android.app.ActivityManager.RunningAppProcessInfo
import org.junit.Assert.assertEquals
import org.junit.Test

class ProcessMemoryTest {
    @Test
    fun namesTheCoreAndTheScreen() {
        val entries = listOf(
            ProcessMemory.Entry("dev.pinohub.app", 100, RunningAppProcessInfo.IMPORTANCE_FOREGROUND_SERVICE, 40 * 1024, 8 * 1024, 20 * 1024, 0, 10 * 1024),
            ProcessMemory.Entry("dev.pinohub.app:ui", 200, RunningAppProcessInfo.IMPORTANCE_FOREGROUND, 150 * 1024, -1, -1, -1, -1),
        )
        assertEquals(
            "dev.pinohub.app (core, pid 100, foreground service): pss 40.0MB (java 8.0MB, native 20.0MB, graphics 0.0MB, code 10.0MB)\n" +
                "dev.pinohub.app:ui (screen, pid 200, foreground): pss 150.0MB (java ?, native ?, graphics ?, code ?)",
            ProcessMemory.render(entries, "dev.pinohub.app"),
        )
    }

    @Test
    fun saysWhenUnknown() {
        assertEquals("(unknown)", ProcessMemory.render(emptyList(), "dev.pinohub.app"))
    }
}
