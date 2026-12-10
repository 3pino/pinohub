package dev.pinohub.hub

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.util.concurrent.ConcurrentHashMap

/**
 * An installed app's launcher icon as a small PNG (base64) for the screen. Cached per package
 * and version: the status is polled every few seconds.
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
            drawable.setBounds(0, 0, PX, PX)
            drawable.draw(Canvas(bmp))
            val out = ByteArrayOutputStream()
            bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
            Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
        } finally {
            bmp.recycle()
        }
    } catch (_: Exception) {
        null
    }
}
