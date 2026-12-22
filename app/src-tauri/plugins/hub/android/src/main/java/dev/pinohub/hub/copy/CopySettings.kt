package dev.pinohub.hub.copy

import android.content.Context
import android.content.SharedPreferences

/** What Android clipboard auto-send keeps (development/push.md, "Android でコピーしたもの"). Plain SharedPreferences. */
class CopySettings(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences("pinohub-copy", Context.MODE_PRIVATE)

    /** The user turned clipboard auto-send on: the watch runs in the core's process ([CopyWatch]). */
    var wanted: Boolean
        get() = prefs.getBoolean("wanted", false)
        set(v) = prefs.edit().putBoolean("wanted", v).apply()

    /** Writes [wanted] synchronously (used before granting READ_LOGS, which may kill the app UID). */
    fun setWantedSync(v: Boolean) {
        prefs.edit().putBoolean("wanted", v).commit()
    }
}
