package dev.pinohub.hub.installer

import org.junit.Assert.assertEquals
import org.junit.Test

class FrontSaveTest {
    private val notSaved = Survey.Gate.Stop(Survey.SAVE_FAILED, "x")
    private val busy = Survey.Gate.Stop("busy", "x")
    private val ask = Survey.Gate.Ask(AppWork("disnans", "Disnans", listOf("通話中"), "m:1"))

    /** An app that answers with [answers], in turn (the last one from then on), and shows its window when opened. */
    private class FakeApp(private vararg val answers: Survey.Gate, visible: Boolean = false, private val shows: Boolean = true) {
        val steps = mutableListOf<String>()
        private var asked = 0
        private var onScreen = visible

        val app = FrontSave.App(
            prepare = {
                steps += "prepare"
                answers[minOf(asked++, answers.size - 1)]
            },
            visible = { onScreen },
            open = {
                steps += "open"
                onScreen = shows
            },
            pause = {},
        )
    }

    @Test fun anAppThatSavesStaysWhereItIs() {
        for (answer in listOf(Survey.Gate.Go, ask, busy)) {
            val fake = FakeApp(answer)
            assertEquals(answer, FrontSave.save(fake.app))
            assertEquals(listOf("prepare"), fake.steps)
        }
    }

    @Test fun anAppThatDoesNotSaveFromTheBackgroundIsAskedInFront() {
        val fake = FakeApp(notSaved, Survey.Gate.Go)
        assertEquals(Survey.Gate.Go, FrontSave.save(fake.app))
        assertEquals(listOf("prepare", "open", "prepare"), fake.steps)
    }

    @Test fun itIsGivenAMomentInFront() {
        val fake = FakeApp(notSaved, notSaved, notSaved, Survey.Gate.Go)
        assertEquals(Survey.Gate.Go, FrontSave.save(fake.app))
        assertEquals(listOf("prepare", "open", "prepare", "prepare", "prepare"), fake.steps)
    }

    @Test fun whatStillDoesNotSaveStaysNotSaved() {
        val fake = FakeApp(notSaved)
        assertEquals(notSaved, FrontSave.save(fake.app))
        assertEquals(listOf("prepare", "open", "prepare", "prepare", "prepare"), fake.steps)
    }

    @Test fun workThatStartedMeanwhileIsAskedAbout() {
        val fake = FakeApp(notSaved, ask)
        assertEquals(ask, FrontSave.save(fake.app))
        assertEquals(listOf("prepare", "open", "prepare"), fake.steps)
    }

    @Test fun anAppInFrontIsNotOpened() {
        val fake = FakeApp(notSaved, visible = true)
        assertEquals(notSaved, FrontSave.save(fake.app))
        assertEquals(listOf("prepare"), fake.steps)
    }

    @Test fun anAppWhoseWindowDoesNotComeIsStillAsked() {
        // The screen is off, or the status cannot be read
        val fake = FakeApp(notSaved, Survey.Gate.Go, shows = false)
        assertEquals(Survey.Gate.Go, FrontSave.save(fake.app))
        assertEquals(listOf("prepare", "open", "prepare"), fake.steps)
    }
}
