package dev.pinohub.hub.share

import android.content.Context
import android.graphics.PixelFormat
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import dev.pinohub.hub.AppLog

/**
 * Watches the left or right edge of the screen while another device controls this one: a strip one pixel wide, over
 * the other apps. There is none for the top and the bottom, where the status bar and the navigation bar are above
 * such a strip. A screen which hides windows of other apps (Android's settings, some dialogs) cannot be left by the
 * edge: the source's own key still brings the input back.
 */
class EdgeStrip(context: Context) {
    private val app = context.applicationContext
    private val main = Handler(Looper.getMainLooper())

    /** Used on the main thread only. */
    private var strip: View? = null

    /** Tells [onReached] each time the pointer is at the edge [side] (`left` or `right`). */
    fun watch(side: String, onReached: () -> Unit) {
        main.post {
            remove()
            val gravity = when (side) {
                "left" -> Gravity.LEFT
                "right" -> Gravity.RIGHT
                else -> return@post
            }
            if (!Settings.canDrawOverlays(app)) {
                AppLog.w(TAG, "no strip at the edge: not allowed over other apps")
                return@post
            }
            val view = object : View(app) {
                override fun onHoverEvent(event: MotionEvent): Boolean {
                    if (event.actionMasked != MotionEvent.ACTION_HOVER_EXIT) onReached()
                    return true
                }
            }
            val params = LayoutParams(
                1,
                LayoutParams.MATCH_PARENT,
                LayoutParams.TYPE_APPLICATION_OVERLAY,
                LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                    LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT,
            )
            params.gravity = gravity
            if (Build.VERSION.SDK_INT >= 30) {
                params.fitInsetsTypes = 0
                params.layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            } else if (Build.VERSION.SDK_INT >= 28) {
                params.layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
            runCatching { app.getSystemService(WindowManager::class.java).addView(view, params) }
                .onSuccess { strip = view }
                .onFailure { AppLog.w(TAG, "no strip at the edge: ${it.javaClass.simpleName}") }
        }
    }

    fun unwatch() {
        main.post { remove() }
    }

    private fun remove() {
        val view = strip ?: return
        strip = null
        runCatching { app.getSystemService(WindowManager::class.java).removeViewImmediate(view) }
    }

    private companion object {
        const val TAG = "Share"
    }
}
