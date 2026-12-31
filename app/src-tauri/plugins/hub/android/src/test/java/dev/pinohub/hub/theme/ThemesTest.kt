package dev.pinohub.hub.theme

import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

// The cases are those of tauri-kit's store.rs, which keeps the same files on a PC
class ThemesTest {
    @get:Rule
    val dir = TemporaryFolder()

    private fun themes(vararg names: String, settings: String? = null): Themes {
        val shared = dir.newFolder("shared")
        File(shared, "themes").mkdirs()
        names.forEach { File(shared, "themes/$it.css").writeText(":root{}") }
        settings?.let { File(shared, "settings.jsonc").writeText(it) }
        return Themes(shared)
    }

    private val written get() = JSONObject(Themes.plain(File(dir.root, "shared/settings.jsonc").readText()))

    private fun JSONObject.names(key: String): List<String> {
        val array = getJSONArray(key)
        return (0 until array.length()).map { array.getString(it) }
    }

    private fun set(scope: String, theme: String, on: Boolean) =
        JSONObject().put("kind", "set").put("scope", scope).put("theme", theme).put("on", on)

    private fun same(same: Boolean) = JSONObject().put("kind", "same").put("same", same)

    private fun order(vararg names: String) = JSONObject().put("kind", "order").put("order", JSONArray(names.toList()))

    @Test
    fun severalThemesApplyInTheListOrder() {
        val themes = themes("a", "b", "c")
        themes.change("fixplor", set("all", "c", true))
        themes.change("fixplor", set("all", "a", true))
        var state = themes.state("fixplor")
        assertEquals(listOf("a", "b", "c"), state.names("themes"))
        assertEquals(listOf("a", "c"), state.names("applied"))
        assertTrue(!written.has("theme"))

        themes.change("fixplor", order("c", "b", "a"))
        state = themes.state("fixplor")
        assertEquals(listOf("c", "a"), state.names("applied"))
        assertEquals(listOf("c", "a"), written.names("themes"))

        themes.change("fixplor", set("all", "c", false))
        themes.change("fixplor", set("all", "a", false))
        assertEquals(emptyList<String>(), themes.state("fixplor").names("applied"))
    }

    @Test
    fun ownThemesApplyToThatAppOnly() {
        val themes = themes("a", "b")
        themes.change("fixplor", set("all", "a", true))

        // Off "the same as all apps": it starts from theirs
        themes.change("fixplor", same(false))
        assertEquals(listOf("a"), themes.state("fixplor").names("own"))
        themes.change("fixplor", set("own", "b", true))
        themes.change("fixplor", set("own", "a", false))
        assertEquals(listOf("b"), themes.state("fixplor").names("applied"))
        assertEquals(listOf("a"), themes.state("disnans").names("applied"))
        assertTrue(themes.state("disnans").isNull("own"))

        themes.change("fixplor", set("own", "b", false))
        assertEquals(emptyList<String>(), themes.state("fixplor").names("own"))

        themes.change("fixplor", same(true))
        assertEquals(listOf("a"), themes.state("fixplor").names("applied"))
        assertTrue(!written.getJSONObject("apps").has("fixplor"))
        assertTrue(!written.getJSONObject("appThemes").has("fixplor"))
    }

    @Test
    fun aChoiceOfAVersionWithOneThemeIsKept() {
        val themes = themes("a", "b", "c", settings = """{"theme":"a","apps":{"fixplor":""}}""")
        assertEquals(listOf("a"), themes.state("disnans").names("all"))
        assertEquals(emptyList<String>(), themes.state("fixplor").names("own"))

        themes.change("fixplor", set("all", "b", true))
        themes.change("fixplor", set("own", "b", true))
        themes.change("fixplor", set("own", "c", true))
        assertEquals(listOf("a", "b"), themes.state("disnans").names("all"))
        assertTrue(!written.has("theme"))

        // The older version writes only its own entries
        val old = written.put("theme", "c")
        old.getJSONObject("apps").put("fixplor", "a")
        File(dir.root, "shared/settings.jsonc").writeText(old.toString())
        assertEquals(listOf("c"), themes.state("fixplor").names("all"))
        assertEquals(listOf("a"), themes.state("fixplor").names("own"))
    }

    @Test
    fun anAppsOwnListIsEnoughAndIsReordered() {
        val themes = themes("a", "b", settings = """{"appThemes":{"fixplor":["a","b"]}}""")
        assertEquals(listOf("a", "b"), themes.state("fixplor").names("own"))

        themes.change("fixplor", order("b", "a"))
        assertEquals(listOf("b", "a"), written.getJSONObject("appThemes").names("fixplor"))
        assertEquals("a", written.getJSONObject("apps").getString("fixplor"))
    }

    @Test
    fun theOrderKeepsThemesWhichAreNotHere() {
        val themes = themes("a", "b", settings = """{"order":["b","later","a"],"themes":["gone"],"theme":"gone"}""")
        val state = themes.state("disnans")
        assertEquals(listOf("b", "a", "gone"), state.names("themes"))
        assertEquals(listOf("gone"), state.names("missing"))
        assertEquals(listOf("gone"), state.names("all"))
        assertEquals(emptyList<String>(), state.names("applied"))
        assertTrue(state.isNull("error"))

        themes.change("disnans", order("a", "b", "gone"))
        assertEquals(listOf("a", "later", "b", "gone"), written.names("order"))
        assertThrows(Themes.Refused::class.java) { themes.change("disnans", set("all", "../x", true)) }
        assertThrows(Themes.Refused::class.java) { themes.change("disnans", JSONObject()) }
    }

    @Test
    fun theOtherEntriesStay() {
        val themes = themes(
            "夜",
            settings = """
                // 手で書いた注記
                {
                  "theme": "夜", /* 全アプリ */
                  "apps": { "fixplor": "" },
                  "imported": ["theme-sakura"],
                }
            """,
        )
        themes.change("disnans", same(false))
        assertEquals("夜", written.getJSONObject("apps").getString("disnans"))
        assertEquals("", written.getJSONObject("apps").getString("fixplor"))
        assertEquals("夜", written.getString("theme"))
        assertEquals("theme-sakura", written.getJSONArray("imported").getString(0))
    }

    @Test
    fun aFileThatCannotBeReadIsNotWrittenOver() {
        val themes = themes("夜", settings = "{ broken")
        assertEquals("テーマの設定ファイルを読み込めません", themes.state("disnans").getString("error"))
        assertThrows(Themes.Refused::class.java) { themes.change("disnans", set("all", "夜", true)) }
        assertEquals("{ broken", File(dir.root, "shared/settings.jsonc").readText())
    }

    @Test
    fun onlyThemesOfTheFolderAreGiven() {
        val themes = themes("夜")
        assertNotNull(themes.file("夜"))
        assertNull(themes.file("../settings"))
        assertNull(themes.file(".夜"))
        assertNull(themes.file("無い"))
    }

    @Test
    fun commentsAndTrailingCommasAreRemovedOutsideStringsOnly() {
        val plain = Themes.plain("""{"a": "// not a comment, ]", /* b */ "c": [1, 2,], // d
            }""")
        assertEquals("// not a comment, ]", JSONObject(plain).getString("a"))
        assertEquals(2, JSONObject(plain).getJSONArray("c").length())
    }
}
