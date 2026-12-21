package dev.pinohub.hub.copy

import android.content.Context
import android.content.SharedPreferences

/** What the copy button keeps (development/push.md, "Android でコピーしたもの"). Plain SharedPreferences. */
class CopySettings(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences("pinohub-copy", Context.MODE_PRIVATE)

    /** The user turned the copy button on: the watch runs in the core's process ([CopyWatch]). */
    var wanted: Boolean
        get() = prefs.getBoolean("wanted", false)
        set(v) = prefs.edit().putBoolean("wanted", v).apply()
}
