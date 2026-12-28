package dev.pinohub.hub.copy

import android.app.KeyguardManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.push.Clips
import dev.pinohub.hub.push.PushClient
import java.util.concurrent.Executors

/**
 * Reads the clipboard automatically after a detected copy and sends it to the user's own devices (Pinohub Clip).
 *
 * Android 10+ lets only a focused window (or the default IME) read the clipboard. Instead of launching a transparent
 * Activity (which calls `onPause()` on the foreground app, creates a task, and can flash transitions/system bars),
 * this attaches a 1x1 `TYPE_APPLICATION_OVERLAY` window that draws nothing, with
 * `FLAG_NOT_TOUCHABLE | FLAG_NOT_TOUCH_MODAL | FLAG_ALT_FOCUSABLE_IM` (no `FLAG_NOT_FOCUSABLE`).
 * Verified against AOSP (Android 17):
 * - `WindowState.canReceiveKeys()` allows a visible overlay with `mActivityRecord == null` to take `mCurrentFocus`,
 *   so `WindowManagerService.isUidFocused()` passes `ClipboardService`'s check.
 * - `FLAG_ALT_FOCUSABLE_IM` without `FLAG_NOT_FOCUSABLE` makes `WindowState.canBeImeTarget()` return false, keeping
 *   the soft keyboard attached to the app underneath.
 * - The window's alpha must stay above 0. `onWindowFocusChanged` follows the input dispatcher's focus (Android 12+),
 *   and SurfaceFlinger reports a drawn window with alpha 0 as not visible to input (`LayerSnapshot::canReceiveInput`):
 *   it is never focused, so nothing is ever read.
 * - Not being an app window, it does not bring back the system bars that a fullscreen app hid
 *   (`InsetsPolicy.canBeTopFullscreenOpaqueWindow`).
 *
 * The window is removed immediately when `onWindowFocusChanged(true)` runs (or after [FOCUS_TIMEOUT_MS] if blocked,
 * e.g. by `HIDE_NON_SYSTEM_OVERLAY_WINDOWS`). Sending runs sequentially on a single worker thread so rapid copies keep
 * order and duplicate/echo suppression is race-free.
 */
object CopyReader {
    private const val TAG = "CopyReader"
    private const val FOCUS_TIMEOUT_MS = 800L

    private val main = Handler(Looper.getMainLooper())
    private val sender = Executors.newSingleThreadExecutor { r ->
        Thread(r, "pinohub-copy-send").apply { isDaemon = true }
    }

    private var activeView: View? = null
    private var activeManager: WindowManager? = null
    private var timeoutRunnable: Runnable? = null

    @Volatile private var lastSignature: String? = null
    @Volatile private var inFlightSignature: String? = null

    /** Records a clip that Pinohub itself put on the clipboard, so it is never echoed back. */
    fun markOwn(signature: String?) {
        if (signature != null) lastSignature = signature
    }

    /** Clears remembered content signature when copy watching is turned off. */
    fun reset() {
        lastSignature = null
        inFlightSignature = null
    }

    /** Captures the current clipboard (briefly taking window focus on Android 10+) and auto-sends if eligible. */
    fun captureAndSend(ctx: Context) {
        val app = ctx.applicationContext
        main.post {
            if (Build.VERSION.SDK_INT < 29) {
                readAndDispatch(app)
                return@post
            }
            // Wait for the already-attached overlay to gain focus and read the latest primary clip.
            if (activeView != null) return@post
            if (!Settings.canDrawOverlays(app)) {
                AppLog.w(TAG, "not sent: no permission to draw over other apps", change = true)
                return@post
            }
            try {
                val wm = app.getSystemService(WindowManager::class.java)
                var handled = false
                val probeView = object : View(app) {
                    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
                        super.onWindowFocusChanged(hasWindowFocus)
                        if (!hasWindowFocus || handled) return
                        handled = true
                        try {
                            readAndDispatch(app)
                        } finally {
                            detach(this)
                        }
                    }
                }.apply {
                    setBackgroundColor(Color.TRANSPARENT)
                    visibility = View.VISIBLE
                }

                val timeout = Runnable {
                    if (!handled) {
                        handled = true
                        val locked = app.getSystemService(KeyguardManager::class.java)?.isKeyguardLocked == true
                        AppLog.w(TAG, "not sent: no focus in $FOCUS_TIMEOUT_MS ms (screen locked: ${if (locked) "yes" else "no"})", change = true)
                        detach(probeView)
                    }
                }
                wm.addView(probeView, windowParams())
                activeView = probeView
                activeManager = wm
                timeoutRunnable = timeout
                main.postDelayed(timeout, FOCUS_TIMEOUT_MS)
            } catch (t: Throwable) {
                AppLog.w(TAG, "not sent: could not attach focus overlay", t, change = true)
                cancel()
            }
        }
    }

    /** The focus window's attributes. Alpha 1 although it must not be seen: see the class comment. */
    internal fun windowParams(): WindowManager.LayoutParams = WindowManager.LayoutParams(
        1,
        1,
        WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
        WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
            WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
            WindowManager.LayoutParams.FLAG_ALT_FOCUSABLE_IM or
            WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
        PixelFormat.TRANSLUCENT,
    ).apply {
        gravity = Gravity.TOP or Gravity.START
        x = 0
        y = 0
        alpha = 1f
        softInputMode = WindowManager.LayoutParams.SOFT_INPUT_STATE_UNCHANGED
        if (Build.VERSION.SDK_INT >= 30) {
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
        }
    }

    /** Detaches any pending focus overlay immediately. */
    fun cancel() {
        if (Looper.myLooper() != main.looper) {
            main.post { cancel() }
            return
        }
        detach(activeView)
    }

    private fun detach(target: View?) {
        if (target == null || target !== activeView) return
        timeoutRunnable?.let { main.removeCallbacks(it) }
        timeoutRunnable = null
        val wm = activeManager
        activeManager = null
        activeView = null
        runCatching { wm?.removeView(target) }
    }

    private fun readAndDispatch(ctx: Context) {
        val clip = runCatching { ctx.getSystemService(ClipboardManager::class.java).primaryClip }.getOrNull()
        val first = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
        if (CopyRules.isOwnAddress(first?.uri?.toString(), ctx.packageName)) {
            AppLog.i(TAG, "not sent: put there by Pinohub", change = true)
            return
        }
        val snapshot = clip?.let { extract(ctx, it) }
        if (snapshot == null) {
            AppLog.i(TAG, "not sent: the clipboard gave nothing to read", change = true)
            return
        }
        if (inFlightSignature != null) AppLog.i(TAG, "waiting: an earlier send has not finished", change = true)
        sender.execute { send(ctx, snapshot) }
    }

    private data class Snapshot(val text: String?, val uri: Uri?, val signature: String?, val sensitive: Boolean)

    private fun extract(ctx: Context, clip: ClipData): Snapshot? {
        if (clip.itemCount <= 0) return null
        val sensitive = clip.description?.extras?.getBoolean(CopyRules.EXTRA_IS_SENSITIVE, false) == true
        val item = clip.getItemAt(0)
        var uri = item.uri
        var text = item.text?.toString() ?: if (uri == null) item.coerceToText(ctx)?.toString() else null
        // A web or app link put there as an address is not a file to open: send the address itself
        if (text.isNullOrBlank() && uri != null && !CopyRules.isFileAddress(uri.scheme)) {
            text = uri.toString()
            uri = null
        }
        val signature = CopyRules.clipSignature(text, uri?.toString())
        return Snapshot(text = text, uri = uri, signature = signature, sensitive = sensitive)
    }

    private fun send(ctx: Context, snapshot: Snapshot) {
        if (!CopyRules.shouldSendClip(snapshot.signature, snapshot.sensitive, lastSignature, inFlightSignature)) {
            AppLog.i(TAG, "not sent: ${CopyRules.skipReason(snapshot.signature, snapshot.sensitive)}", change = true)
            return
        }
        val sig = snapshot.signature ?: return
        inFlightSignature = sig
        val isFile = snapshot.text.isNullOrBlank()
        val started = SystemClock.elapsedRealtime()
        fun took() = "${SystemClock.elapsedRealtime() - started} ms"
        try {
            when {
                !snapshot.text.isNullOrBlank() -> {
                    Clips.sendText(ctx, snapshot.text, emptyList())
                    lastSignature = sig
                    AppLog.i(TAG, "sent: text, ${snapshot.text.length} chars, ${took()}", change = true)
                }
                snapshot.uri != null -> {
                    Clips.sendFile(ctx, snapshot.uri, emptyList())
                    lastSignature = sig
                    AppLog.i(TAG, "sent: file, ${took()}", change = true)
                }
            }
        } catch (t: Throwable) {
            val why = CopyRules.failureReason(t, isFile, offline = PushClient.http() == null)
            AppLog.w(TAG, "not sent: $why, ${took()}", change = true)
        } finally {
            if (inFlightSignature == sig) inFlightSignature = null
        }
    }
}
