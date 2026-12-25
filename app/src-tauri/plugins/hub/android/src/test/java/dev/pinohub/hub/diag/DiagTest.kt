package dev.pinohub.hub.diag

import dev.pinohub.hub.AppLog
import dev.pinohub.hub.tunnel.TunnelOptions
import dev.threepino.diag.NativeLog
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

/** Secrets stay out of the diagnostic log and report. */
class DiagTest {
    private val dir: File = Files.createTempDirectory("pinohub-diag").toFile()

    @After
    fun cleanUp() {
        AppLog.mask = { it }
        dir.deleteRecursively()
    }

    @Test
    fun theSecretsKeysAndSignInLinksAreMasked() {
        val text = "up with 0123456789abcdef and pw-of-the-exit\n" +
            "peer nodekey:0a1b2c3d privkey:ffff mkey:abcd discokey:ee11\n" +
            "visit https://hs.example/register/nodekey:0a1b2c3d or https://hs.example/register/Xy_12-ab now"
        val masked = DiagMask.mask(text, listOf("0123456789abcdef", "pw-of-the-exit"))
        for (secret in listOf("0123456789abcdef", "pw-of-the-exit", "0a1b2c3d", "ffff", "abcd", "ee11", "Xy_12-ab")) {
            assertFalse("$secret in $masked", masked.contains(secret))
        }
        assertTrue(masked, masked.contains("up with [REDACTED] and [REDACTED]"))
        assertTrue(masked, masked.contains("https://hs.example/register/[REDACTED] now"))
        assertEquals(masked, DiagMask.mask(masked, emptyList()))
        // Nothing, or too short to be looked for: the text stays
        assertEquals("port 1081", DiagMask.mask("port 1081", listOf("", "10", "108")))
    }

    @Test
    fun whatIsUnderTheControlServerSetHereIsMasked() {
        val servers = listOf("https://hs.example:8443/", "", "https://")
        val text = "control: https://hs.example:8443/oidc/start?state=Zq93kd, https://hs.example:8443/a1b2c3\n" +
            "Get \"https://hs.example:8443/key?v=115\": timeout; https://hs.example:8443 and https://other.example/docs"
        val masked = DiagMask.mask(text, emptyList(), servers)
        for (secret in listOf("Zq93kd", "a1b2c3", "key?v=115", "oidc")) {
            assertFalse("$secret in $masked", masked.contains(secret))
        }
        // The server's own address stays: it tells what was asked
        assertTrue(masked, masked.contains("Get \"https://hs.example:8443/[REDACTED]\": timeout"))
        assertTrue(masked, masked.contains("https://hs.example:8443 and https://other.example/docs"))
        assertEquals(masked, DiagMask.mask(masked, emptyList(), servers))
    }

    @Test
    fun theExitsUserNameIsNotCutOutOfTheLogs() {
        val saved = TunnelOptions(authKey = "key-of-pino", exitUser = "pino", exitPassword = "word-of-pino")
        val secrets = DiagReport.secrets(saved, null, "adguard-password", "vpn-password")
        val masked = DiagMask.mask("pinohub: key-of-pino word-of-pino adguard-password vpn-password", secrets)
        assertEquals("pinohub: [REDACTED] [REDACTED] [REDACTED] [REDACTED]", masked)
    }

    @Test
    fun aLogIsMaskedBeforeItIsCut() {
        val file = File(dir, "core.log")
        val secret = "SECRET-0123456789"
        // The report's share of the file begins in the middle of the secret
        file.writeText("old line\n".repeat(2000) + "key is $secret here\n" + "z".repeat(80) + "\n")
        val text = DiagReport.tail(file, 100) { DiagMask.mask(it, listOf(secret)) }!!
        assertFalse(text, text.contains("456789"))
        assertTrue(text, text.startsWith("(…cut)\n"))
        assertTrue(text, text.length < 130)
        assertNull(DiagReport.tail(File(dir, "none.log"), 100) { it })
        // What a log emptied under a running core starts with
        File(dir, "emptied.log").writeText("\u0000\u0000\u0000after\n")
        assertEquals("after", DiagReport.tail(File(dir, "emptied.log"), 100) { it })
    }

    @Test
    fun theLogTakesNoSecretAndNoExceptionMessage() {
        NativeLog.initDir(dir, "core")
        AppLog.mask = { DiagMask.mask(it, listOf("tunnel-secret-42")) }
        AppLog.i("Test", "starting with tunnel-secret-42")
        AppLog.w("Test", "cannot send", java.io.FileNotFoundException("/storage/emulated/0/holiday.jpg"))
        AppLog.e("Test", "start failed", IllegalStateException("bad key tunnel-secret-42"), withMessage = true)
        val log = NativeLog.read()
        assertTrue(log, log.contains("starting with [REDACTED]"))
        assertTrue(log, log.contains("cannot send: FileNotFoundException"))
        assertTrue(log, log.contains("start failed (bad key [REDACTED])"))
        assertFalse(log, log.contains("tunnel-secret-42"))
        assertFalse(log, log.contains("holiday"))
    }

    @Test
    fun everyChangeOfStateIsWritten() {
        NativeLog.initDir(dir, "core")
        repeat(3) {
            AppLog.i("Test", "connected as someone", change = true)
            AppLog.w("Test", "connection lost", change = true)
            AppLog.e("Test", "start failed", IllegalStateException("no"), change = true)
            AppLog.i("Test", "a line that says the same again")
        }
        val log = NativeLog.read()
        fun count(what: String) = log.lineSequence().count { it.contains(what) }
        assertEquals(log, 3, count("connected as someone #"))
        assertEquals(log, 3, count("connection lost #"))
        assertEquals(log, 3, count("start failed #"))
        // Without the number NativeLog thins it out
        assertEquals(log, 1, count("a line that says the same again"))
    }

    @Test
    fun aLongMessageGoesOutInParts() {
        assertEquals(listOf("one line"), AppLog.chunks("one line"))
        assertEquals(listOf(""), AppLog.chunks(""))
        assertEquals(listOf("a | b", "cdefg", "h"), AppLog.chunks("a\nb\n\ncdefgh", max = 5))
        val parts = AppLog.chunks((1..100).joinToString("\n") { "line number $it" }, max = 200)
        assertTrue(parts.size > 1)
        assertTrue(parts.all { it.length <= 200 })
        assertTrue(parts.last().endsWith("line number 100"))
    }
}
