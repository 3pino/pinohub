package dev.pinohub.hub.copy

import android.content.Context
import android.content.SharedPreferences

/** What the copy button keeps (development/push.md, "Android でコピーしたもの"). Plain SharedPreferences. */
class CopySettings(context: Context) {
    private val prefs: SharedPreferences =
        context.applicationContext.getSharedPreferences("pinohub-copy", Context.MODE_PRIVATE)

    /** The user turned the copy button on (the accessibility service is then on, but while a pause lasts). */
    var wanted: Boolean
        get() = prefs.getBoolean("wanted", false)
        set(v) = prefs.edit().putBoolean("wanted", v).apply()

    /** The app the service is off for now (Offsave's list of the apps to pause for); null when not paused. */
    var pausePackage: String?
        get() = prefs.getString("pause_package", null)
        set(v) = prefs.edit().putString("pause_package", v).apply()

    var pauseStartedAt: Long
        get() = prefs.getLong("pause_started_at", 0)
        set(v) = prefs.edit().putLong("pause_started_at", v).apply()

    /** Offsave's list as last read from the server: Android packages. */
    var pauseApps: Set<String>
        get() = prefs.getStringSet("pause_apps", null)?.toSet() ?: emptySet()
        set(v) = prefs.edit().putStringSet("pause_apps", v).apply()

    /** When [pauseApps] was read (ms); 0: to read again. */
    var pauseAppsReadAt: Long
        get() = prefs.getLong("pause_apps_read_at", 0)
        set(v) = prefs.edit().putLong("pause_apps_read_at", v).apply()
}
