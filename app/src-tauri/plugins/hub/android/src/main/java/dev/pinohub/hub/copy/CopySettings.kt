package dev.pinohub.hub.copy

import android.content.Context
import android.content.SharedPreferences

/** Kept the same as the unified folder's settings by [dev.pinohub.hub.data.DataFolder]. */
class CopySettings(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    var wanted: Boolean
        get() = prefs.getBoolean("wanted", false)
        set(v) = prefs.edit().putBoolean("wanted", v).apply()

    companion object {
        const val PREFS = "pinohub-copy"
    }
}
