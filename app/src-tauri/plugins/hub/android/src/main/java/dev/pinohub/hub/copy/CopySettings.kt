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

    /** Writes [wanted] synchronously (used before granting READ_LOGS, which may kill the app UID). */
    fun setWantedSync(v: Boolean) {
        prefs.edit().putBoolean("wanted", v).commit()
    }

    /** The last dragged position of the button (fractions in 0..1 of the allowed range), or null for the default. */
    var position: CopyRules.Position?
        get() {
            if (!prefs.contains(KEY_POS_X) || !prefs.contains(KEY_POS_Y)) return null
            val x = prefs.getFloat(KEY_POS_X, Float.NaN)
            val y = prefs.getFloat(KEY_POS_Y, Float.NaN)
            if (!x.isFinite() || !y.isFinite()) return null
            return CopyRules.Position(x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
        }
        set(v) {
            val edit = prefs.edit()
            if (v == null || !v.x.isFinite() || !v.y.isFinite()) {
                edit.remove(KEY_POS_X).remove(KEY_POS_Y)
            } else {
                edit.putFloat(KEY_POS_X, v.x.coerceIn(0f, 1f)).putFloat(KEY_POS_Y, v.y.coerceIn(0f, 1f))
            }
            edit.apply()
        }

    private companion object {
        const val KEY_POS_X = "pos_x"
        const val KEY_POS_Y = "pos_y"
    }
}
