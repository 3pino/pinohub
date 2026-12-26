package dev.pinohub.hub.core

import dev.threepino.updaterestart.WorkKind
import java.util.UUID
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * The work of the core that an update of pinohub itself would interrupt. tauri-kit's `UpdateRestart.begin` keeps the
 * same for other apps to be asked about; pinohub cannot read that back, and asks about its own work here.
 */
object OwnWork {
    /** The names of the work in progress, and the mark that confirms interrupting it and nothing that starts later. */
    data class Snapshot(val labels: List<String>, val mark: String)

    private class Active(val kind: WorkKind, val interrupt: (() -> Unit)?)

    private val instance = UUID.randomUUID().toString()
    private val lock = ReentrantLock()
    private val ended = lock.newCondition()
    private var latest = 0L
    private val active = LinkedHashMap<Long, Active>()

    /** Registers work until the returned handle is closed. [interrupt], when given, ends it before the update. */
    fun begin(kind: WorkKind, interrupt: (() -> Unit)? = null): AutoCloseable {
        val number = lock.withLock {
            active[++latest] = Active(kind, interrupt)
            latest
        }
        return AutoCloseable {
            lock.withLock {
                active.remove(number)
                ended.signalAll()
            }
        }
    }

    fun <T> during(kind: WorkKind, interrupt: (() -> Unit)? = null, block: () -> T): T {
        val work = begin(kind, interrupt)
        try {
            return block()
        } finally {
            work.close()
        }
    }

    fun snapshot(): Snapshot = lock.withLock {
        val labels = active.values.map { it.kind }.distinct().sorted().map { it.label }
        Snapshot(labels, "$instance:$latest")
    }

    /** Ends what can be ended, and waits until it has, [limitMs] at most. The rest goes with the process. */
    fun interrupt(limitMs: Long = 10_000) {
        val stopping = lock.withLock { active.filterValues { it.interrupt != null } }
        stopping.values.forEach { runCatching { it.interrupt?.invoke() } }
        var left = TimeUnit.MILLISECONDS.toNanos(limitMs)
        lock.withLock {
            while (stopping.keys.any { it in active } && left > 0) left = ended.awaitNanos(left)
        }
    }
}
