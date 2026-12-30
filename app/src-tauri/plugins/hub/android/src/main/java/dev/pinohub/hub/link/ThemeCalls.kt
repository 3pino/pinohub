package dev.pinohub.hub.link

import android.content.Context
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.ParcelFileDescriptor
import dev.pinohub.hub.sync.SyncCore
import dev.pinohub.hub.theme.Themes
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException

/**
 * The themes for [LinkProvider]'s callers (development/link.md, "テーマ"): `theme` and `theme_select`, and a theme's
 * CSS as a file. They are in the shared storage, which pinohub reads with "all files access" (Android 11).
 */
internal object ThemeCalls {
    private const val UNSAVED = "テーマを保存できません"

    fun state(app: String): Bundle = answer(themes()?.state(app) ?: JSONObject().put("available", false))

    /** [arg]: `{"scope": "all" | "own", "theme": string | null}`. */
    fun select(ctx: Context, app: String, arg: String?): Bundle {
        val themes = themes() ?: return refused(UNSAVED)
        return try {
            val choice = JSONObject(arg ?: "")
            themes.select(app, choice.getString("scope"), if (choice.isNull("theme")) null else choice.getString("theme"))
            // Pinohub Sync takes the change to the user's other devices
            SyncCore.wake(ctx)
            answer(themes.state(app))
        } catch (e: Themes.Refused) {
            refused(e.message ?: UNSAVED)
        } catch (e: JSONException) {
            refused(UNSAVED)
        }
    }

    fun css(name: String): ParcelFileDescriptor {
        val file = themes()?.file(name) ?: throw FileNotFoundException()
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
    }

    /** Null without access to the files. */
    private fun themes(): Themes? =
        if (Build.VERSION.SDK_INT >= SyncCore.MIN_SDK && Environment.isExternalStorageManager()) {
            Themes(File(Environment.getExternalStorageDirectory(), ".3pino-works/shared"))
        } else {
            null
        }

    private fun answer(state: JSONObject): Bundle = Bundle().apply {
        putInt("v", Link.VERSION)
        putString("state", state.toString())
    }

    private fun refused(why: String): Bundle = Bundle().apply {
        putInt("v", Link.VERSION)
        putString("error", why)
    }
}
