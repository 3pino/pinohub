package dev.pinohub.hub.installer

/**
 * Has an app save before its update, with its window brought to the front when it does not save from behind: a screen
 * in the background may not run, and then an app that holds what must not be lost (drafts, unsent messages) answers
 * with an error every time. No Android API, so it is tested on the JVM ([ScreenInstall] does the work).
 */
object FrontSave {
    /** How long its window has to come to the front. */
    private const val SHOW_TRIES = 10
    private const val SHOW_STEP_MS = 500L

    /** Asked again this often once it is in front: its screen needs a moment to run again, or is being made. */
    private const val ASK_TRIES = 3
    private const val ASK_STEP_MS = 1_000L

    class App(
        /** Asks it to save and interrupt. */
        val prepare: () -> Survey.Gate,
        /** Whether its window is on screen. */
        val visible: () -> Boolean,
        /** Brings its window to the front. */
        val open: () -> Unit,
        val pause: (Long) -> Unit = Thread::sleep,
    )

    /** The answer of the last time it was asked. */
    fun save(app: App): Survey.Gate {
        var gate = app.prepare()
        // In front already: it is not the background that keeps it from saving
        if (!notSaved(gate) || app.visible()) return gate
        app.open()
        var looked = 0
        while (looked++ < SHOW_TRIES && !app.visible()) app.pause(SHOW_STEP_MS)
        for (i in 1..ASK_TRIES) {
            app.pause(ASK_STEP_MS)
            gate = app.prepare()
            if (!notSaved(gate)) break
        }
        return gate
    }

    fun notSaved(gate: Survey.Gate) = gate is Survey.Gate.Stop && gate.code == Survey.SAVE_FAILED
}
