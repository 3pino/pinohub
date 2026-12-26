package dev.pinohub.hub.core

import dev.threepino.updaterestart.WorkKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.concurrent.thread

class OwnWorkTest {
    @Test fun namesEachKindOnceAndTheMarkMovesWithNewWork() {
        val first = OwnWork.begin(WorkKind.DOWNLOAD)
        val before = OwnWork.snapshot()
        val sends = List(2) { OwnWork.begin(WorkKind.SEND) }
        val now = OwnWork.snapshot()
        assertEquals(listOf("送信中", "ダウンロード中"), now.labels)
        assertNotEquals(before.mark, now.mark)
        sends.forEach { it.close() }
        // Ended work does not ask again
        val after = OwnWork.snapshot().mark
        first.close()
        assertEquals(after, OwnWork.snapshot().mark)
        assertTrue(OwnWork.snapshot().labels.isEmpty())
    }

    @Test fun interruptWaitsForWhatCanBeEnded() {
        var display: AutoCloseable? = null
        display = OwnWork.begin(WorkKind.DISPLAY) {
            thread {
                Thread.sleep(50)
                display!!.close()
            }
        }
        val send = OwnWork.begin(WorkKind.SEND)
        try {
            OwnWork.interrupt(limitMs = 5_000)
            // A send cannot be ended: it goes with the process
            assertEquals(listOf("送信中"), OwnWork.snapshot().labels)
        } finally {
            send.close()
        }
    }

    @Test fun interruptGivesUpAfterTheLimit() {
        val stuck = OwnWork.begin(WorkKind.DISPLAY) { throw IllegalStateException("x") }
        try {
            OwnWork.interrupt(limitMs = 50)
            assertEquals(listOf("拡張画面の接続中"), OwnWork.snapshot().labels)
        } finally {
            stuck.close()
        }
    }
}
