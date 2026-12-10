package dev.pinohub.hub

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Path
import android.graphics.RectF
import android.graphics.drawable.AdaptiveIconDrawable
import android.graphics.drawable.Drawable
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.util.concurrent.ConcurrentHashMap

/**
 * An installed app's launcher icon as a small PNG (base64) for the screen. Cached per package
 * and version: the status is polled every few seconds.
 *
 * Adaptive icons are drawn on a rounded square (the shape of the 3pino Works icons and of the
 * screen's placeholders), not with the launcher's mask (a circle on Pixel).
 */
object Icons {
    private const val PX = 96
    private val cache = ConcurrentHashMap<String, Pair<String, String>>()

    fun pngBase64(ctx: Context, pkg: String): String? {
        val version = Companions.versionName(ctx, pkg) ?: return null
        cache[pkg]?.let { (v, png) -> if (v == version) return png }
        val png = draw(ctx, pkg) ?: return null
        cache[pkg] = version to png
        return png
    }

    private fun draw(ctx: Context, pkg: String): String? = try {
        val drawable = ctx.packageManager.getApplicationIcon(pkg)
        val bmp = Bitmap.createBitmap(PX, PX, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(bmp)
            if (drawable is AdaptiveIconDrawable) drawAdaptive(canvas, drawable)
            else {
                drawable.setBounds(0, 0, PX, PX)
                drawable.draw(canvas)
            }
            val out = ByteArrayOutputStream()
            bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
            Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
        } finally {
            bmp.recycle()
        }
    } catch (_: Exception) {
        null
    }

    /** The layers are 108 dp with the visible 72 dp in the middle: draw them 1.5x, clipped to the square. */
    private fun drawAdaptive(canvas: Canvas, icon: AdaptiveIconDrawable) {
        val r = PX * RADIUS
        canvas.clipPath(Path().apply { addRoundRect(RectF(0f, 0f, PX.toFloat(), PX.toFloat()), r, r, Path.Direction.CW) })
        val pad = PX / 4
        for (layer: Drawable? in listOf(icon.background, icon.foreground)) {
            layer ?: continue
            layer.setBounds(-pad, -pad, PX + pad, PX + pad)
            layer.draw(canvas)
        }
    }

    /** works' make-app-icons: rx 224 of 1024. */
    private const val RADIUS = 224f / 1024f
}
