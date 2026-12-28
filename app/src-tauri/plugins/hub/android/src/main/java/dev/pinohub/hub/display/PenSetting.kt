package dev.pinohub.hub.display

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.provider.Settings
import dev.pinohub.hub.AppLog

/**
 * Lenovo's tablets have a list of apps that run at the highest refresh rate (Settings, the screen's refresh rate).
 * While one of those is in front, the system reads fingers faster and the pen not at all (development/display.md).
 * The values are Lenovo's own settings, which any app can read; other devices have none of them.
 */
object PenSetting {
    /** What the settings say of this app. */
    data class State(
        /** This app is in the list. */
        val listed: Boolean,
        /** The pen is kept in every app, whatever the list says (「全画面手書き入力」). */
        val everywhere: Boolean,
        /** The kind of refresh rate the user chose, as Lenovo stores it; 0: not stored. */
        val mode: Float,
    ) {
        /** The pen does nothing on this app's screens. In the standard kind the list is not used. */
        val penOff get() = listed && !everywhere && mode != STANDARD
    }

    private const val STANDARD = 60f

    /** Null: a device without the list, or an app that was never put in it. */
    fun read(context: Context): State? = runCatching { read(context.contentResolver, context.packageName) }.getOrNull()

    private fun read(resolver: ContentResolver, app: String): State? {
        val listed = Settings.System.getInt(resolver, "highRefresh_$app", -1)
        if (listed < 0) return null
        return State(
            listed = listed == 1,
            everywhere = Settings.System.getInt(resolver, "auto_refresh_support_pen_switch", 0) == 1,
            mode = Settings.System.getFloat(resolver, "key_all_rates", 0f),
        )
    }

    /** The system's screen with the list: Lenovo's refresh rate screen, else the display settings. */
    fun open(context: Context) {
        fun start(action: String) = context.startActivity(Intent(action).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        runCatching { start("com.zui.settings.SCREEN_REFRESH_RATE") }
            .recoverCatching { start(Settings.ACTION_DISPLAY_SETTINGS) }
            .onFailure { AppLog.w("PenSetting", "the display settings did not open", it, change = true) }
    }
}
