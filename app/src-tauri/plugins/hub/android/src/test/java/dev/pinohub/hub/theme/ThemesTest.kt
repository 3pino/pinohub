package dev.pinohub.hub.theme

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

    @Test
    fun anAppShowsTheThemeOfAllAppsUnlessItHasItsOwn() {
        val themes = themes("さくら", "夜", settings = """{"theme":"さくら","apps":{"fixplor":"夜","offsave":""}}""")
        val disnans = themes.state("disnans")
        assertEquals("さくら", disnans.getString("applied"))
        assertTrue(disnans.isNull("own"))
        assertEquals(2, disnans.getJSONArray("themes").length())
        assertEquals("夜", themes.state("fixplor").getString("applied"))
        assertEquals("", themes.state("offsave").getString("applied"))
    }

    @Test
    fun aChosenThemeWithoutAFileIsTheStandardLook() {
        val state = themes(settings = """{"theme":"まだ"}""").state("disnans")
        assertEquals("まだ", state.getString("all"))
        assertEquals("", state.getString("applied"))
        assertTrue(state.isNull("error"))
    }

    @Test
    fun theOtherEntriesStayWhenOneIsChosen() {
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
        themes.select("disnans", "own", "夜")
        assertEquals("夜", written.getJSONObject("apps").getString("disnans"))
        assertEquals("", written.getJSONObject("apps").getString("fixplor"))
        assertEquals("夜", written.getString("theme"))
        assertEquals("theme-sakura", written.getJSONArray("imported").getString(0))

        themes.select("disnans", "own", null)
        assertTrue(!written.getJSONObject("apps").has("disnans"))
        themes.select("disnans", "all", "")
        assertEquals("", written.getString("theme"))
    }

    @Test
    fun aFileThatCannotBeReadIsNotWrittenOver() {
        val themes = themes("夜", settings = "{ broken")
        assertEquals("テーマの設定ファイルを読み込めません", themes.state("disnans").getString("error"))
        assertThrows(Themes.Refused::class.java) { themes.select("disnans", "all", "夜") }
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
