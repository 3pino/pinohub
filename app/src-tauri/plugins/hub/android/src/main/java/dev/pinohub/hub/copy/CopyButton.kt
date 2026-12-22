package dev.pinohub.hub.copy

import android.content.ComponentCallbacks
import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.graphics.Rect
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowInsets
import android.view.WindowManager
import android.widget.ImageView
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import kotlin.math.roundToInt

/**
 * The clipboard-sync button over the other apps for [SHOW_MS] after a copy (the log does not say where the copy was).
 * It starts at the right edge, can be dragged anywhere on screen (its position is saved as fractions of the usable
 * screen so it stays on screen across rotations and different screen sizes), and does not time out while being dragged.
 * Tapping it sends what was copied ([CopySendActivity]). Needs the permission to draw over other apps (given through
 * Shizuku when the button is turned on).
 */
object CopyButton {
    private const val TAG = "CopyButton"
    const val SHOW_MS = 5_000L
    private const val SIZE_DP = 48
    private const val ICON_PAD_DP = 12
    private const val MARGIN_DP = 12
    private const val BG_COLOR = 0xFF111B17.toInt()
    private const val ACCENT_COLOR = 0xFF3BC59E.toInt()
    private const val BORDER_COLOR = 0xCC3BC59E.toInt()
    private const val DRAG_ALPHA = 0.9f

    private val main = Handler(Looper.getMainLooper())
    private var view: View? = null
    private var manager: WindowManager? = null
    private var layoutParams: WindowManager.LayoutParams? = null
    private var appContext: Context? = null
    private var configCallbacks: ComponentCallbacks? = null
    private var buttonSize = 0
    private var buttonMargin = 0
    private var dragging = false
    private val hideLater = Runnable { hide() }

    fun show(ctx: Context) {
        val app = ctx.applicationContext
        main.post {
            // Do not tear the button out from under the user's finger if another copy event arrives mid-drag
            if (dragging && view != null) return@post
            hide()
            if (!Settings.canDrawOverlays(app)) {
                AppLog.w(TAG, "no permission to draw over other apps")
                return@post
            }
            try {
                val wm = app.getSystemService(WindowManager::class.java)
                val settings = CopySettings(app)
                val density = app.resources.displayMetrics.density
                val size = (SIZE_DP * density).roundToInt()
                val margin = (MARGIN_DP * density).roundToInt()
                val pad = (ICON_PAD_DP * density).roundToInt()
                val stroke = (1.5f * density).roundToInt().coerceAtLeast(1)
                val touchSlop = ViewConfiguration.get(app).scaledTouchSlop
                val (screenW, screenH, bounds) = screenBounds(app, wm, size)
                val (left, top) = CopyRules.place(size, margin, screenW, screenH, settings.position, bounds)

                val params = WindowManager.LayoutParams(
                    size,
                    size,
                    WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
                    WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                        WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                        WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                    PixelFormat.TRANSLUCENT,
                ).apply {
                    gravity = Gravity.TOP or Gravity.START
                    x = left
                    y = top
                    if (Build.VERSION.SDK_INT >= 30) {
                        layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
                    }
                }

                val image = ImageView(app).apply {
                    setImageResource(R.drawable.pinohub_ic_clipboard_sync)
                    imageTintList = ColorStateList.valueOf(ACCENT_COLOR)
                    scaleType = ImageView.ScaleType.FIT_CENTER
                    setPadding(pad, pad, pad, pad)
                    background = GradientDrawable().apply {
                        shape = GradientDrawable.OVAL
                        setColor(BG_COLOR)
                        setStroke(stroke, BORDER_COLOR)
                    }
                    contentDescription = app.getString(R.string.pinohub_copy_send)
                    elevation = 6 * density
                    setOnClickListener {
                        // While the button is still there: an app may start an activity from the back only with a window shown
                        runCatching {
                            app.startActivity(
                                Intent(app, CopySendActivity::class.java)
                                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION),
                            )
                        }.onFailure { AppLog.w(TAG, "the send cannot start", it) }
                        hide()
                    }
                }

                var down = false
                var activePointerId = MotionEvent.INVALID_POINTER_ID
                var downRawX = 0f
                var downRawY = 0f
                var startX = 0
                var startY = 0

                image.setOnTouchListener { v, event ->
                    when (event.actionMasked) {
                        MotionEvent.ACTION_DOWN -> {
                            down = true
                            dragging = false
                            activePointerId = event.getPointerId(0)
                            downRawX = event.rawX
                            downRawY = event.rawY
                            startX = params.x
                            startY = params.y
                            v.isPressed = true
                            // Never hide while the finger is down (whether the user taps or starts dragging)
                            main.removeCallbacks(hideLater)
                            true
                        }
                        MotionEvent.ACTION_MOVE -> {
                            if (!down || event.getPointerId(0) != activePointerId) return@setOnTouchListener true
                            val dx = event.rawX - downRawX
                            val dy = event.rawY - downRawY
                            if (!dragging && CopyRules.isDrag(dx, dy, touchSlop)) {
                                dragging = true
                                v.isPressed = false
                                v.alpha = DRAG_ALPHA
                            }
                            if (dragging) {
                                val (_, _, current) = screenBounds(app, wm, size)
                                val (nx, ny) = CopyRules.clamp((startX + dx).roundToInt(), (startY + dy).roundToInt(), current)
                                if (nx != params.x || ny != params.y) {
                                    params.x = nx
                                    params.y = ny
                                    runCatching { wm.updateViewLayout(v, params) }
                                }
                            }
                            true
                        }
                        MotionEvent.ACTION_POINTER_UP -> {
                            // If the dragging finger lifted while another finger remained down, finish the drag cleanly
                            if (down && event.getPointerId(event.actionIndex) == activePointerId) {
                                down = false
                                activePointerId = MotionEvent.INVALID_POINTER_ID
                                v.isPressed = false
                                v.alpha = 1f
                                if (dragging) {
                                    dragging = false
                                    savePosition(app, wm, size, params, settings)
                                }
                                scheduleHide()
                            }
                            true
                        }
                        MotionEvent.ACTION_UP -> {
                            if (!down) return@setOnTouchListener true
                            down = false
                            activePointerId = MotionEvent.INVALID_POINTER_ID
                            v.isPressed = false
                            v.alpha = 1f
                            if (dragging) {
                                dragging = false
                                savePosition(app, wm, size, params, settings)
                                scheduleHide()
                            } else {
                                v.performClick()
                            }
                            true
                        }
                        MotionEvent.ACTION_CANCEL -> {
                            down = false
                            activePointerId = MotionEvent.INVALID_POINTER_ID
                            v.isPressed = false
                            v.alpha = 1f
                            if (dragging) {
                                dragging = false
                                // Do not persist an interrupted gesture (such as a system edge-back swipe)
                                reposition()
                            }
                            scheduleHide()
                            true
                        }
                        else -> false
                    }
                }

                val callbacks = object : ComponentCallbacks {
                    override fun onConfigurationChanged(newConfig: Configuration) {
                        reposition()
                        // Window metrics can finish updating on the next main-loop pass after a rotation or fold change
                        main.post { if (view === image) reposition() }
                    }

                    @Suppress("OVERRIDE_DEPRECATION")
                    override fun onLowMemory() {}
                }

                wm.addView(image, params)
                view = image
                manager = wm
                layoutParams = params
                appContext = app
                buttonSize = size
                buttonMargin = margin
                configCallbacks = callbacks
                dragging = false
                app.registerComponentCallbacks(callbacks)
                scheduleHide()
            } catch (t: Throwable) {
                AppLog.w(TAG, "the button cannot be shown", t)
                hide()
            }
        }
    }

    private fun scheduleHide() {
        main.removeCallbacks(hideLater)
        main.postDelayed(hideLater, SHOW_MS)
    }

    private fun savePosition(
        app: Context,
        wm: WindowManager,
        size: Int,
        params: WindowManager.LayoutParams,
        settings: CopySettings,
    ) {
        val (_, _, bounds) = screenBounds(app, wm, size)
        settings.position = CopyRules.toPosition(params.x, params.y, bounds, settings.position)
    }

    private fun reposition() {
        val app = appContext ?: return
        val wm = manager ?: return
        val v = view ?: return
        val params = layoutParams ?: return
        val (screenW, screenH, bounds) = screenBounds(app, wm, buttonSize)
        val (nx, ny) = if (dragging) {
            CopyRules.clamp(params.x, params.y, bounds)
        } else {
            CopyRules.place(buttonSize, buttonMargin, screenW, screenH, CopySettings(app).position, bounds)
        }
        if (nx != params.x || ny != params.y) {
            params.x = nx
            params.y = ny
            runCatching { wm.updateViewLayout(v, params) }
        }
    }

    private fun screenBounds(app: Context, wm: WindowManager, size: Int): Triple<Int, Int, CopyRules.Bounds> {
        return if (Build.VERSION.SDK_INT >= 30) {
            val metrics = wm.currentWindowMetrics
            val rect = metrics.bounds
            val insets = runCatching {
                metrics.windowInsets.getInsetsIgnoringVisibility(
                    WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout(),
                )
            }.getOrNull()
            val bounds = CopyRules.bounds(
                rect.width(),
                rect.height(),
                size,
                insets?.left ?: 0,
                insets?.top ?: 0,
                insets?.right ?: 0,
                insets?.bottom ?: 0,
            )
            Triple(rect.width(), rect.height(), bounds)
        } else {
            val dm = app.resources.displayMetrics
            val rect = Rect(0, 0, dm.widthPixels, dm.heightPixels)
            Triple(rect.width(), rect.height(), CopyRules.bounds(rect.width(), rect.height(), size))
        }
    }

    fun hide() {
        if (Looper.myLooper() != main.looper) {
            main.post { hide() }
            return
        }
        main.removeCallbacks(hideLater)
        dragging = false
        val callbacks = configCallbacks
        configCallbacks = null
        val app = appContext
        appContext = null
        if (callbacks != null && app != null) runCatching { app.unregisterComponentCallbacks(callbacks) }
        val v = view
        view = null
        val wm = manager
        manager = null
        layoutParams = null
        if (v != null) runCatching { wm?.removeView(v) }
    }
}
