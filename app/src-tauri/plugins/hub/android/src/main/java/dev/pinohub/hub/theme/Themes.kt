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
 * (development/link.md). The files and their meaning are as tauri-kit's `tauri-plugin-theme` keeps them on a PC
 * (`store.rs`), in `shared/`: `themes/<name>.css`, and `settings.jsonc` with
 * - `themes`: the themes of all apps, applied in this order (a later one wins)
 * - `appThemes.<id>`: the themes of one app which does not follow all apps
 * - `order`: the order of the list; a theme not in it comes after, by name
 * - `apps.<id>`: the last of `appThemes.<id>` ("" when there is none). Released apps tell by it that an app has its
 *   own themes, so it is still written. An app with neither follows all apps.
 * - `theme` (and an `apps.<id>` which does not match its list): the choice of a version with one theme. It counts over
 *   the list. `theme` is no longer written, and is removed when the list of all apps is.
 *
 * Pinohub Sync keeps these files the same on the user's devices.
 */
class Themes(private val shared: File) {
    /** A failure with a message for the screen. */
    class Refused(message: String) : Exception(message)

    private val settings = File(shared, "settings.jsonc")
    private val themes = File(shared, "themes")

    /** What the screen of the app [app] shows, without the CSS ([file] gives it). */
    fun state(app: String): JSONObject {
        var error: String? = null
        val map = try {
            read()
        } catch (e: Refused) {
            error = e.message
            JSONObject()
        }
        val files = names()
        val all = allOf(map)
        val own = ownOf(map, app)
        val list = inOrder(files + all + own.orEmpty(), strings(map.opt(ORDER)))
        fun listed(on: List<String>) = list.filter { it in on }
        val applied = listed(own ?: all).filter { it in files }
        return JSONObject()
            .put("available", true)
            .put("themes", JSONArray(list))
            .put("missing", JSONArray(list.filter { it !in files }))
            .put("all", JSONArray(listed(all)))
            // null: the same as all apps
            .put("own", own?.let { JSONArray(listed(it)) } ?: JSONObject.NULL)
            .put("applied", JSONArray(applied))
            .put("error", error ?: JSONObject.NULL)
    }

    /**
     * Makes a change of [app]'s screen (`store::Change` of the crate): `{kind: "set", scope, theme, on}`,
     * `{kind: "same", same}` or `{kind: "order", order}`. The other entries of the file stay.
     */
    @Synchronized
    fun change(app: String, change: JSONObject) {
        val map = read()
        val order = strings(map.opt(ORDER))
        try {
            when (change.getString("kind")) {
                "set" -> set(map, app, change.getString("scope"), change.getString("theme"), change.getBoolean("on"), order)
                "same" -> if (change.getBoolean("same")) {
                    putOwn(map, app, null)
                } else if (ownOf(map, app) == null) {
                    putOwn(map, app, inOrder(allOf(map), order))
                }
                "order" -> reorder(map, order, strings(change.getJSONArray("order")))
                else -> throw Refused(UNSAVED)
            }
        } catch (e: JSONException) {
            throw Refused(UNSAVED)
        }
        write(map.toString(2) + "\n")
    }

    /** The file of a theme; null when there is none of that name. */
    fun file(name: String): File? = File(themes, "$name.css").takeIf { valid(name) && it.isFile }

    private fun set(map: JSONObject, app: String, scope: String, theme: String, on: Boolean, order: List<String>) {
        if (!valid(theme) || (scope != "all" && scope != "own")) throw Refused(UNSAVED)
        // This app's own, while it follows all apps, starts from theirs
        val before = if (scope == "all") allOf(map) else ownOf(map, app) ?: allOf(map)
        val next = inOrder(if (on) before + theme else before - theme, order)
        if (scope == "all") putAll(map, next) else putOwn(map, app, next)
    }

    private fun reorder(map: JSONObject, order: List<String>, shown: List<String>) {
        if (!shown.all(::valid)) throw Refused(UNSAVED)
        val next = merged(order, shown)
        // Every list goes into the new order, so that its last one stays the one which wins
        if (map.has(THEMES) || map.has(THEME)) putAll(map, inOrder(allOf(map), next))
        val apps = listOf(APPS, APP_THEMES)
            .flatMap { map.optJSONObject(it)?.keys()?.asSequence()?.toList().orEmpty() }
            .distinct()
        for (app in apps) ownOf(map, app)?.let { putOwn(map, app, inOrder(it, next)) }
        map.put(ORDER, JSONArray(next))
    }

    private fun names(): List<String> = themes.listFiles().orEmpty()
        .filter { it.isFile && it.name.endsWith(".css") }
        .map { it.name.removeSuffix(".css") }
        .filter(::valid)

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
        private const val THEMES = "themes"
        private const val THEME = "theme"
        private const val APP_THEMES = "appThemes"
        private const val APPS = "apps"
        private const val ORDER = "order"
        private const val UNREADABLE = "テーマの設定ファイルを読み込めません"
        private const val UNSAVED = "テーマを保存できません"

        private fun valid(name: String) = name.isNotEmpty() && !name.startsWith(".") && name.none { it == '/' || it == '\\' }

        /** The theme names of an entry, each once. */
        private fun strings(value: Any?): List<String> {
            val array = value as? JSONArray ?: return emptyList()
            return (0 until array.length()).mapNotNull { array.opt(it) as? String }.distinct()
        }

        /** The themes of [list], unless [last] (what a version with one theme writes) no longer matches it. */
        private fun chosen(list: Any?, last: String?): List<String> {
            val names = list?.let { strings(it) }
            val picked = if (names != null && (last == null || (names.lastOrNull() ?: "") == last)) names else listOfNotNull(last)
            return picked.filter(::valid)
        }

        private fun allOf(map: JSONObject) = chosen(map.opt(THEMES), map.opt(THEME) as? String)

        /** The app's own themes; null when it follows all apps. */
        private fun ownOf(map: JSONObject, app: String): List<String>? {
            val list = map.optJSONObject(APP_THEMES)?.opt(app)
            val last = map.optJSONObject(APPS)?.opt(app) as? String
            return if (list == null && last == null) null else chosen(list, last)
        }

        private fun putAll(map: JSONObject, names: List<String>) {
            map.put(THEMES, JSONArray(names))
            // A `theme` left as it is would count over the new list
            map.remove(THEME)
        }

        /** This app's own themes, or (null) that it follows all apps. */
        private fun putOwn(map: JSONObject, app: String, names: List<String>?) {
            if (names == null) {
                map.optJSONObject(APPS)?.remove(app)
                map.optJSONObject(APP_THEMES)?.remove(app)
                return
            }
            val apps = map.optJSONObject(APPS) ?: JSONObject()
            map.put(APPS, apps.put(app, names.lastOrNull() ?: ""))
            val lists = map.optJSONObject(APP_THEMES) ?: JSONObject()
            map.put(APP_THEMES, lists.put(app, JSONArray(names)))
        }

        /** Those of [order] first, then the others by name. */
        private fun inOrder(names: List<String>, order: List<String>): List<String> {
            val set = names.toSet()
            return order.filter { it in set } + (set - order.toSet()).sorted()
        }

        /** [order] with the [shown] names put where those names were; its others (files not here) keep their places. */
        private fun merged(order: List<String>, shown: List<String>): List<String> {
            val next = ArrayDeque(shown)
            val out = order.mapNotNull { if (it in shown) next.removeFirstOrNull() else it }
            return out + next
        }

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
