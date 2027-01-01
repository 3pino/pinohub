package dev.pinohub.hub.share

import android.accessibilityservice.AccessibilityService
import android.graphics.PixelFormat
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.view.accessibility.AccessibilityEvent
import dev.pinohub.hub.AppLog

/**
 * Watches one edge of the screen while another device controls this one: a strip one pixel wide, as an
 * accessibility overlay, which is above the system bars and which apps cannot hide. The service asks for nothing
 * of the screen's content. [AccessibilitySetting] turns it on while it is needed.
 */
class EdgeService : AccessibilityService() {
    private var strip: View? = null

    override fun onServiceConnected() {
        instance = this
        val listener = connected
        // Turned on with nobody to use it (a process which ended before it turned it off): off again
        if (listener == null) disableSelf() else listener()
    }

    /** Tells [onReached] each time the pointer is at the edge [side] (`left`, `right`, `top`, `bottom`). */
    fun watch(side: String, onReached: () -> Unit) {
        main.post {
            remove()
            val (gravity, across) = when (side) {
                "left" -> Gravity.LEFT to false
                "right" -> Gravity.RIGHT to false
                "top" -> Gravity.TOP to true
                "bottom" -> Gravity.BOTTOM to true
                else -> return@post
            }
            val view = object : View(this) {
                override fun onHoverEvent(event: MotionEvent): Boolean {
                    if (event.actionMasked != MotionEvent.ACTION_HOVER_EXIT) onReached()
                    return true
                }
            }
            val params = LayoutParams(
                if (across) LayoutParams.MATCH_PARENT else 1,
                if (across) 1 else LayoutParams.MATCH_PARENT,
                LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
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
            runCatching { getSystemService(WindowManager::class.java).addView(view, params) }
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
        runCatching { getSystemService(WindowManager::class.java).removeViewImmediate(view) }
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        gone()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        gone()
        super.onDestroy()
    }

    private fun gone() {
        remove()
        if (instance === this) instance = null
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() = Unit

    companion object {
        private const val TAG = "Share"
        private val main = Handler(Looper.getMainLooper())

        /** The service while it is on. It runs in the process of Pinohub's resident service. */
        @Volatile
        var instance: EdgeService? = null
            private set

        /** Set while the service is wanted: called when it comes on. */
        @Volatile
        var connected: (() -> Unit)? = null
    }
}
