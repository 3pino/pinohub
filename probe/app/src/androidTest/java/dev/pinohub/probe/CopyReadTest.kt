package dev.pinohub.probe

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.WindowInsets
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.pinohub.hub.copy.CopyReader
import dev.pinohub.hub.push.Clips
import java.util.concurrent.atomic.AtomicInteger
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** Runs CopyReader itself, with the app in the background, and records whether each copy was read. */
@RunWith(AndroidJUnit4::class)
class CopyReadTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val app: Context = instrumentation.targetContext
    private val expectAll = InstrumentationRegistry.getArguments().getString("expect") != "none"

    @Before
    fun setUp() {
        shell("appops set ${app.packageName} SYSTEM_ALERT_WINDOW allow")
        shell("input keyevent KEYCODE_WAKEUP")
        shell("wm dismiss-keyguard")
        shell("input keyevent KEYCODE_HOME")
        SystemClock.sleep(5_000)
        assertTrue(Settings.canDrawOverlays(app))
    }

    @Test
    fun copyWhileAnotherAppIsInFront() {
        val results = (1..5).map { copyAndRead("home $it") }
        Log.i(TAG, "RESULT home: ms until sent $results")
        check(results)
    }

    @Test
    fun copyOverAFullscreenApp() {
        val intent = Intent(app, FullscreenActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val activity = instrumentation.startActivitySync(intent)
        SystemClock.sleep(5_000)
        val decor = activity.window.decorView
        val barsShown = AtomicInteger()
        var visibleBefore = true
        instrumentation.runOnMainSync {
            visibleBefore = decor.rootWindowInsets.isVisible(WindowInsets.Type.statusBars())
            decor.setOnApplyWindowInsetsListener { view, insets ->
                if (insets.isVisible(WindowInsets.Type.statusBars())) barsShown.incrementAndGet()
                view.onApplyWindowInsets(insets)
            }
        }
        Log.i(TAG, "fullscreen: status bar visible before the copies: $visibleBefore")
        assertFalse(visibleBefore)
        val results = (1..3).map { copyAndRead("fullscreen $it").also { SystemClock.sleep(1_000) } }
        Log.i(TAG, "RESULT fullscreen: ms until sent $results, insets with a visible status bar ${barsShown.get()}")
        instrumentation.runOnMainSync { activity.finish() }
        assertEquals(0, barsShown.get())
        check(results)
    }

    @Test
    fun copyWhileAnotherAppHasTheKeyboardOpen() {
        shell("am start -W -n ${instrumentation.context.packageName}/dev.pinohub.probe.TypingActivity")
        SystemClock.sleep(30_000) // the first start of a keyboard is slow on an emulator
        Log.i(TAG, "typing: before the copies, ${inputShown()}")
        val results = (1..3).map { copyAndRead("typing $it").also { SystemClock.sleep(2_000) } }
        val after = inputShown()
        Log.i(TAG, "RESULT typing: ms until sent $results, after the copies $after")
        assertEquals("mInputShown=true", after)
        check(results)
    }

    private fun inputShown(): String =
        Regex("mInputShown=\\w+").find(shell("dumpsys input_method"))?.value ?: "mInputShown not found"

    /** Copies, has CopyReader read it, and returns the ms until it was sent (null: not sent). */
    private fun copyAndRead(label: String): Long? {
        val text = "$label ${SystemClock.uptimeMillis()}"
        instrumentation.runOnMainSync {
            app.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("probe", text))
        }
        SystemClock.sleep(500)
        val start = SystemClock.uptimeMillis()
        CopyReader.captureAndSend(app)
        while (SystemClock.uptimeMillis() - start < 3_000) {
            Clips.sent[text]?.let { return it - start }
            SystemClock.sleep(10)
        }
        return null
    }

    private fun check(results: List<Long?>) {
        if (expectAll) {
            assertTrue("not all sent: $results", results.all { it != null })
        } else {
            assertTrue("sent although nothing was expected: $results", results.all { it == null })
        }
    }

    private fun shell(command: String): String =
        ParcelFileDescriptor.AutoCloseInputStream(instrumentation.uiAutomation.executeShellCommand(command))
            .use { it.readBytes().decodeToString() }

    private companion object {
        const val TAG = "CopyProbe"
    }
}
