package dev.pinohub.hub.copy

import android.content.Context
import android.content.Intent
import android.graphics.PixelFormat
import android.graphics.Rect
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.ImageView
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.R
import kotlin.math.roundToInt

/**
 * Pinohub's icon over the other apps for [SHOW_MS] after a copy, at the right edge of the screen (the log does not
 * say where the copy was). Tapping it sends what was copied ([CopySendActivity]). Needs the permission to draw over
 * other apps (given through Shizuku when the button is turned on).
 */
object CopyButton {
    private const val TAG = "CopyButton"
    const val SHOW_MS = 5_000L
    private const val SIZE_DP = 48
    private const val MARGIN_DP = 12

    private val main = Handler(Looper.getMainLooper())
    private var view: View? = null
    private var manager: WindowManager? = null
    private val hideLater = Runnable { hide() }

    fun show(ctx: Context) {
        val app = ctx.applicationContext
        main.post {
            hide()
            if (!Settings.canDrawOverlays(app)) {
                AppLog.w(TAG, "no permission to draw over other apps")
                return@post
            }
            try {
                val wm = app.getSystemService(WindowManager::class.java)
                val density = app.resources.displayMetrics.density
                val size = (SIZE_DP * density).roundToInt()
                val screen = if (Build.VERSION.SDK_INT >= 30) {
                    wm.currentWindowMetrics.bounds
                } else {
                    val dm = app.resources.displayMetrics
                    Rect(0, 0, dm.widthPixels, dm.heightPixels)
                }
                val (left, top) = CopyRules.place(size, (MARGIN_DP * density).roundToInt(), screen.width(), screen.height())
                val image = ImageView(app).apply {
                    setImageDrawable(app.packageManager.getApplicationIcon(app.packageName))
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
