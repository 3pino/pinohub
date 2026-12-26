package dev.pinohub.hub.installer

import dev.threepino.updaterestart.UpdateRestartClient.Answer
import dev.threepino.updaterestart.UpdateRestartClient.Status
import dev.threepino.updaterestart.UpdateRestartClient.Work
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SurveyTest {
    private val disnans = Catalog.byId("disnans")!!
    private val fixplor = Catalog.byId("fixplor")!!
    private val call = Work("call", "通話中")
    private val files = Work("files", "ファイル操作中")

    private fun status(vararg work: Work, visible: Boolean = true) = Status("1.0.0", visible, work.toList(), "m:1")

    private val running = mapOf(
        "disnans" to Answer.Running(status(call)),
        "fixplor" to Answer.Running(status(files)),
    )

    private fun survey(ids: List<String>, tailnet: Boolean = true, own: Work? = null): List<AppWork> =
        Survey.survey(ids, Catalog.ENTRIES, tailnet) {
            if (it.id == "pinohub" && own != null) Answer.Running(status(own)) else running[it.id] ?: Answer.NotRunning
        }

    @Test fun onlyWhatWouldBeInterrupted() {
        assertEquals(listOf(AppWork("fixplor", "Fixplor", listOf("ファイル操作中"), "m:1")), survey(listOf("fixplor")))
        assertTrue(survey(listOf("offsave")).isEmpty())
    }

    @Test fun pinohubsUpdateAlsoCutsTheOtherAppsOverItsTailnet() {
        val send = Work("send", "送信中")
        // Fixplor's file work goes on; Disnans' call would be cut
        assertEquals(listOf("pinohub", "disnans"), survey(listOf("pinohub"), own = send).map { it.id })
        assertEquals(listOf("pinohub"), survey(listOf("pinohub"), tailnet = false, own = send).map { it.id })
        // Updated too: all of its work
        assertEquals(listOf("pinohub", "disnans", "fixplor"), survey(listOf("pinohub", "fixplor"), own = send).map { it.id })
        assertTrue(survey(listOf("pinohub"), tailnet = false).isEmpty())
        // Pinohub's own work is interrupted only by its own update
        assertEquals(listOf("disnans"), survey(listOf("disnans"), own = send).map { it.id })
    }

    @Test fun anAppWithoutTheMechanismIsNotAskedAbout() {
        for (answer in listOf(Answer.Unsupported, Answer.NoReply, Answer.Failed("x"), Answer.NotRunning)) {
            assertTrue(Survey.survey(listOf("disnans"), Catalog.ENTRIES, true) { answer }.isEmpty())
        }
    }

    @Test fun whatWasConfirmedIsNotAskedAgain() {
        val found = survey(listOf("disnans", "fixplor"))
        assertEquals(listOf("fixplor"), Survey.unconfirmed(found, mapOf("disnans" to "m:1", "fixplor" to "m:0")).map { it.id })
    }

    @Test fun installsOnlyAfterTheAppHasSaved() {
        for (answer in listOf(Answer.Ready, Answer.NotRunning, Answer.Unsupported)) {
            assertEquals(Survey.Gate.Go, Survey.gate(disnans, answer))
        }
        assertEquals(
            Survey.Gate.Ask(AppWork("fixplor", "Fixplor", listOf("ファイル操作中"), "m:1")),
            Survey.gate(fixplor, Answer.Confirm(status(files))),
        )
        for (answer in listOf(Answer.Busy, Answer.NoReply, Answer.Failed("x"), Answer.Running(status()))) {
            assertTrue("$answer", Survey.gate(disnans, answer) is Survey.Gate.Stop)
        }
    }

    @Test fun opensAgainOnlyWhatWasOnScreen() {
        assertTrue(Survey.reopen(Answer.Running(status())))
        assertTrue(!Survey.reopen(Answer.Running(status(visible = false))))
        assertTrue(!Survey.reopen(Answer.NotRunning))
        // A version without the mechanism
        assertTrue(Survey.reopen(Answer.Unsupported))
    }
}
