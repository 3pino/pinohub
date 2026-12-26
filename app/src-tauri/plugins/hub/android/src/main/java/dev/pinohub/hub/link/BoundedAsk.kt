package dev.pinohub.hub.link

import java.util.concurrent.Callable
import java.util.concurrent.ExecutorService
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit

/**
 * A question that may hang, asked with a limit: the caller waits [timeoutMs] at most. While one is unanswered, no
 * other is asked (one thread of [executor] waits for it); after [giveUpMs] it is left behind and asked anew, as
 * what it was asked of may be gone (a core started again).
 */
class BoundedAsk<T>(
    private val timeoutMs: Long,
    private val giveUpMs: Long,
    private val executor: ExecutorService,
    private val now: () -> Long = { System.nanoTime() / 1_000_000 },
    private val question: () -> T,
) {
    private var asking: Future<T>? = null
    private var askedAt = 0L

    /** The answer; null when none comes in time, or the question failed. */
    fun ask(): T? {
        val answer = synchronized(this) {
            val time = now()
            asking?.takeUnless { it.isDone || time - askedAt >= giveUpMs }
                ?: executor.submit(Callable { question() }).also {
                    asking = it
                    askedAt = time
                }
        }
        return runCatching { answer.get(timeoutMs, TimeUnit.MILLISECONDS) }.getOrNull()
    }
}
