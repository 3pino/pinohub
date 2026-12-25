package dev.pinohub.hub.copy

import android.content.Context
import android.content.SharedPreferences

/**
 * What Android clipboard auto-send keeps (development/push.md, "Android でコピーしたもの"). Plain SharedPreferences, kept the
 * same as the unified folder's settings by [dev.pinohub.hub.data.DataFolder].
 */
class CopySettings(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** The user turned clipboard auto-send on: the watch runs in the core's process ([CopyWatch]). */
    var wanted: Boolean
        get() = prefs.getBoolean("wanted", false)
        set(v) = prefs.edit().putBoolean("wanted", v).apply()

    companion object {
        const val PREFS = "pinohub-copy"
    }
}
