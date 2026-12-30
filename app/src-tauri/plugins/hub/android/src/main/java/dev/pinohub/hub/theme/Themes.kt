package dev.pinohub.hub.theme

import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/**
 * The themes of the 3pino Works apps in the shared storage, which pinohub reads and writes for them on a phone
 * (development/link.md). The files are as tauri-kit's `tauri-plugin-theme` keeps them on a PC, in `shared/`:
 * `themes/<name>.css`, and `settings.jsonc` with `theme` (all apps) and `apps.<id>` (one app; absent: the same as
 * all apps). "" is the standard look. Pinohub Sync keeps these files the same on the user's devices.
 */
class Themes(private val shared: File) {
    /** A failure with a message for the screen. */
    class Refused(message: String) : Exception(message)

    private val settings = File(shared, "settings.jsonc")
    private val themes = File(shared, "themes")

    /** What the app [app] shows, without the CSS ([file] gives it). */
    fun state(app: String): JSONObject {
        var error: String? = null
        val map = try {
            read()
        } catch (e: Refused) {
            error = e.message
            JSONObject()
        }
        val names = names()
        val all = map.opt(THEME) as? String ?: ""
        val own = map.optJSONObject(APPS)?.opt(app) as? String
        val chosen = own ?: all
        return JSONObject()
            .put("available", true)
            .put("all", all)
            .put("own", own ?: JSONObject.NULL)
            .put("themes", JSONArray(names))
            .put("applied", if (chosen in names) chosen else "")
            .put("error", error ?: JSONObject.NULL)
    }

    /**
     * Chooses [theme] for all apps (`scope` "all") or for [app] alone ("own"; null: the same as all apps). The other
     * entries of the file stay.
     */
    @Synchronized
    fun select(app: String, scope: String, theme: String?) {
        if (theme != null && theme.isNotEmpty() && !valid(theme)) throw Refused(UNSAVED)
        val map = read()
        when (scope) {
            "all" -> map.put(THEME, theme ?: "")
            "own" -> {
                val apps = map.optJSONObject(APPS) ?: JSONObject()
                if (theme == null) apps.remove(app) else apps.put(app, theme)
                map.put(APPS, apps)
            }
            else -> throw Refused(UNSAVED)
        }
        write(map.toString(2) + "\n")
    }

    /** The file of a theme; null when there is none of that name. */
    fun file(name: String): File? = File(themes, "$name.css").takeIf { valid(name) && it.isFile }

    private fun names(): List<String> = themes.listFiles().orEmpty()
        .filter { it.isFile && it.name.endsWith(".css") }
        .map { it.name.removeSuffix(".css") }
        .filter(::valid)
        .sorted()

    private fun read(): JSONObject {
        if (!settings.exists()) return JSONObject()
        return try {
            val text = plain(settings.readText().removePrefix("\uFEFF"))
            if (text.isBlank()) JSONObject() else JSONObject(text)
        } catch (e: IOException) {
            throw Refused(UNREADABLE)
        } catch (e: JSONException) {
            throw Refused(UNREADABLE)
        }
    }

    // Through a file the sync leaves alone (a name that starts with "."), so that no half of it is seen
    private fun write(text: String) {
        try {
            shared.mkdirs()
            val next = File(shared, ".settings.jsonc.tmp")
            next.writeText(text)
            Files.move(next.toPath(), settings.toPath(), StandardCopyOption.REPLACE_EXISTING)
        } catch (e: IOException) {
            throw Refused(UNSAVED)
        }
    }

    companion object {
        private const val THEME = "theme"
        private const val APPS = "apps"
        private const val UNREADABLE = "テーマの設定ファイルを読み込めません"
        private const val UNSAVED = "テーマを保存できません"

        private fun valid(name: String) = name.isNotEmpty() && !name.startsWith(".") && name.none { it == '/' || it == '\\' }

        /** JSON with comments and trailing commas (JSONC) as plain JSON. */
        fun plain(text: String): String {
            val out = StringBuilder(text.length)
            var i = 0
            var quoted = false
            while (i < text.length) {
                val c = text[i]
                if (quoted) {
                    out.append(c)
                    if (c == '\\' && i + 1 < text.length) {
                        out.append(text[i + 1])
                        i++
                    } else if (c == '"') {
                        quoted = false
                    }
                } else if (c == '/' && text.getOrNull(i + 1) == '/') {
                    while (i + 1 < text.length && text[i + 1] != '\n') i++
                } else if (c == '/' && text.getOrNull(i + 1) == '*') {
                    val end = text.indexOf("*/", i + 2)
                    i = if (end < 0) text.length else end + 1
                    out.append(' ')
                } else {
                    if (c == '}' || c == ']') {
                        var last = out.length - 1
                        while (last >= 0 && out[last].isWhitespace()) last--
                        if (last >= 0 && out[last] == ',') out.deleteCharAt(last)
                    }
                    quoted = c == '"'
                    out.append(c)
                }
                i++
            }
            return out.toString()
        }
    }
}
