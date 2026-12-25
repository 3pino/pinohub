package dev.pinohub.hub.tunnel

import java.io.File
import java.nio.file.Files
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class CrashReportsTest {
    private lateinit var dir: File

    @Before
    fun setUp() {
        dir = Files.createTempDirectory("crash_reports").toFile()
    }

    @After
    fun tearDown() {
        dir.deleteRecursively()
    }

    private fun report(name: String, modified: Long, goLog: String?, metadata: String? = null) {
        val d = File(dir, name).apply { mkdirs() }
        goLog?.let { File(d, "go.log").writeText(it) }
        metadata?.let { File(d, "metadata.json").writeText(it) }
        d.setLastModified(modified)
    }

    @Test
    fun noneWhenTheFolderIsMissingOrEmpty() {
        assertNull(CrashReports.render(File(dir, "nothing")) { it })
        assertNull(CrashReports.render(dir) { it })
        assertEquals(0, CrashReports.count(dir))
    }

    @Test
    fun newestFirstAndOnlyTheLatestAreShown() {
        for (i in 1..5) report("r$i", i * 1_000L, "fatal error: $i")
        val out = CrashReports.render(dir) { it }!!
        assertTrue(out, out.startsWith("5 saved (newest 3 shown)"))
        assertTrue(out, out.indexOf("fatal error: 5") < out.indexOf("fatal error: 4"))
        assertTrue(out, out.indexOf("fatal error: 4") < out.indexOf("fatal error: 3"))
        assertTrue(out, !out.contains("fatal error: 2"))
    }

    @Test
    fun showsTheStartOfALongLogAndSaysItWasCut() {
        report("r", 1_000, "panic: boom\n" + "goroutine 1 [running]:\n".repeat(2_000))
        val e = CrashReports.list(dir, maxChars = 100).single()
        assertTrue(e.text, e.text.startsWith("panic: boom"))
        assertTrue(e.text, e.text.endsWith("(…cut)"))
        assertTrue(e.text.length < 130)
    }

    @Test
    fun isMaskedBeforeItIsCut() {
        // The cut at 100 characters falls in the middle of the secret
        report("r", 1_000, "x".repeat(90) + " SECRET-0123456789\n" + "goroutine 1 [running]:\n".repeat(100))
        val hide = { text: String -> text.replace("SECRET-0123456789", "[REDACTED]") }
        val text = CrashReports.list(dir, maxChars = 100, mask = hide).single().text
        assertTrue(text, !text.contains("SECRET"))
        assertTrue(text, text.contains("[REDACT"))
    }

    @Test
    fun aShortLogIsShownWhole() {
        report("r", 1_000, "fatal error: concurrent map writes\n")
        assertEquals("fatal error: concurrent map writes", CrashReports.list(dir).single().text)
    }

    @Test
    fun readsWhenItCrashed() {
        report("r", 1_000, "x", """{"source":"pinohub","crashedAt":"2026-12-14T21:00:02Z"}""")
        val at = CrashReports.list(dir).single().crashedAt
        assertTrue(at, Regex("""\d{4}-\d{2}-\d{2} \d{2}:\d{2}:02""").matches(at))
    }

    @Test
    fun missingPartsDoNotBreakIt() {
        report("no-log", 2_000, null)
        report("empty-log", 1_000, "", "not json")
        val all = CrashReports.list(dir)
        assertEquals("(no go.log)", all[0].text)
        assertEquals("", all[0].crashedAt)
        assertEquals("(empty)", all[1].text)
    }
}
