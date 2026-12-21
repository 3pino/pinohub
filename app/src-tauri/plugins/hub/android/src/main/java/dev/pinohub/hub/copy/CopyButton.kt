package dev.pinohub.hub.copy

import android.accessibilityservice.AccessibilityService
import android.content.Intent
import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.ImageView
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import kotlin.math.roundToInt

/**
 * Pinohub's icon over the other apps for [SHOW_MS] after a copy, centered where the copy was tapped. Tapping it
 * sends what was copied ([CopySendActivity]). An accessibility overlay: it needs no permission of its own, and
 * goes with the service.
 */
object CopyButton {
    private const val TAG = "CopyButton"
    const val SHOW_MS = 5_000L
    private const val SIZE_DP = 48

    private val main = Handler(Looper.getMainLooper())
    private var view: View? = null
    private var manager: WindowManager? = null
    private val hideLater = Runnable { hide() }

    fun show(service: AccessibilityService, at: Rect?) {
        main.post {
            hide()
            try {
                val wm = service.getSystemService(WindowManager::class.java)
                val density = service.resources.displayMetrics.density
                val size = (SIZE_DP * density).roundToInt()
                val screen = if (Build.VERSION.SDK_INT >= 30) {
                    wm.currentWindowMetrics.bounds
                } else {
                    val dm = service.resources.displayMetrics
                    Rect(0, 0, dm.widthPixels, dm.heightPixels)
                }
                val (left, top) = CopyRules.place(at?.centerX(), at?.centerY(), size, screen.width(), screen.height())
                val image = ImageView(service).apply {
                    setImageDrawable(service.packageManager.getApplicationIcon(service.packageName))
                    contentDescription = service.getString(R.string.pinohub_copy_send)
                    elevation = 6 * density
                    setOnClickListener {
                        hide()
                        service.startActivity(
                            Intent(service, CopySendActivity::class.java)
                                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION),
                        )
                    }
                }
                val params = WindowManager.LayoutParams(
                    size,
                    size,
                    WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
                    WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                        WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                        WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
                    PixelFormat.TRANSLUCENT,
                ).apply {
                    gravity = Gravity.TOP or Gravity.START
                    x = left
                    y = top
                }
                wm.addView(image, params)
                view = image
                manager = wm
                main.postDelayed(hideLater, SHOW_MS)
            } catch (t: Throwable) {
                AppLog.w(TAG, "the button cannot be shown", t)
            }
        }
    }

    fun hide() {
        if (Looper.myLooper() != main.looper) {
            main.post { hide() }
            return
        }
        main.removeCallbacks(hideLater)
        val v = view ?: return
        view = null
        runCatching { manager?.removeView(v) }
        manager = null
    }
}
