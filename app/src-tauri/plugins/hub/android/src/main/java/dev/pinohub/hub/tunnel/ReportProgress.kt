package dev.pinohub.hub.tunnel

import java.util.concurrent.atomic.AtomicInteger

/**
 * How far the report is, for the progress bar. The screen asks now and then (`report_progress`);
 * [Report.build] and the connection tests move it. One report at a time is expected; a second one
 * starts the count again.
 */
object ReportProgress {
    data class State(val running: Boolean, val done: Int, val total: Int, val label: String)

    private val done = AtomicInteger(0)
    @Volatile private var total = 1
    @Volatile private var label = ""
    @Volatile private var running = false

    fun begin(total: Int, label: String) {
        this.total = total.coerceAtLeast(1)
        this.label = label
        done.set(0)
        running = true
    }

    /** One step is done; [label] (if given) says what comes next. */
    fun advance(label: String? = null) {
        if (label != null) this.label = label
        done.incrementAndGet()
    }

    fun end() {
        done.set(total)
        running = false
    }

    fun state(): State = State(running, done.get().coerceAtMost(total), total, label)

    /** Whole percent for the bar (0 to 100). */
    fun percent(state: State): Int = if (state.total <= 0) 0 else (state.done * 100 / state.total).coerceIn(0, 100)
}
