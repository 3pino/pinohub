package dev.pinohub.hub.link

import java.util.concurrent.Callable
import java.util.concurrent.ExecutorService
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit

/**
 * A question that may hang, asked with a limit: the caller waits [timeoutMs] at most, and however often it is asked
 * meanwhile, one thread of [executor] waits for the answer.
 */
class BoundedAsk<T>(
    private val timeoutMs: Long,
    private val executor: ExecutorService,
    private val question: () -> T,
) {
    private var asking: Future<T>? = null

    /** The answer; null when none comes in time, or the question failed. */
    fun ask(): T? {
        val answer = synchronized(this) {
            asking?.takeUnless { it.isDone } ?: executor.submit(Callable { question() }).also { asking = it }
        }
        return runCatching { answer.get(timeoutMs, TimeUnit.MILLISECONDS) }.getOrNull()
    }
}
