package dev.pinohub.hub.core

import dev.threepino.updaterestart.UpdateRestart
import dev.threepino.updaterestart.WorkKind
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** [cancel] ends the work before an update of pinohub, which waits a moment for [block] to clean up. */
fun <T> duringWork(kind: WorkKind, cancel: (() -> Unit)? = null, block: () -> T): T {
    val ended = CountDownLatch(1)
    val work = UpdateRestart.begin(kind) {
        if (cancel != null) {
            cancel()
            ended.await(5, TimeUnit.SECONDS)
        }
    }
    try {
        return block()
    } finally {
        work.close()
        ended.countDown()
    }
}
