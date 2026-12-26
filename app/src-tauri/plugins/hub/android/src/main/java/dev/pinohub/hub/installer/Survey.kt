package dev.pinohub.hub.installer

import dev.threepino.updaterestart.UpdateRestartClient.Answer

/** The work in progress of one app, which updating it would interrupt. [mark] confirms it and nothing that starts later. */
data class AppWork(val id: String, val name: String, val work: List<String>, val mark: String)

/**
 * What the apps screen asks about before it installs, and what an app's answer means (the same rules as a PC's,
 * `src-tauri/src/apps/running.rs`). No Android API, so it is tested on the JVM.
 */
object Survey {
    /** The kinds of work that go over pinohub's tailnet: they are cut when pinohub is replaced. */
    private val OVER_PINOHUB = setOf("call", "send", "transfer")

    /**
     * The work that updating [ids] would interrupt: of the running apps among them (pinohub included) and, as pinohub's
     * update cuts its tailnet, the calls, sends and transfers of the other apps. [status] is asked only for those.
     */
    fun survey(
        ids: Collection<String>,
        entries: List<Catalog.Entry>,
        tailnet: Boolean,
        status: (Catalog.Entry) -> Answer,
    ): List<AppWork> {
        val self = UpdateRules.SELF in ids
        return entries.mapNotNull { entry ->
            val found = when {
                entry.id in ids -> running(entry, status(entry)) { true }
                self && tailnet -> running(entry, status(entry)) { it in OVER_PINOHUB }
                else -> null
            }
            found?.takeIf { it.work.isNotEmpty() }
        }
    }

    private fun running(entry: Catalog.Entry, answer: Answer, kind: (String) -> Boolean): AppWork? {
        val status = (answer as? Answer.Running)?.status ?: return null
        return AppWork(entry.id, entry.name, status.work.filter { kind(it.kind) }.map { it.label }, status.mark)
    }

    /** The work of [found] that the user has not agreed to interrupt ([confirmed]: app id to mark). */
    fun unconfirmed(found: List<AppWork>, confirmed: Map<String, String>): List<AppWork> =
        found.filter { confirmed[it.id] != it.mark }

    /** Whether an install may go on after the app was told to save and interrupt. */
    sealed class Gate {
        object Go : Gate()

        /** Work that was not confirmed is in progress. */
        data class Ask(val work: AppWork) : Gate()

        /** It did not save: nothing is installed. [detail] is why, for the log. */
        data class Stop(val code: String, val message: String, val detail: String = "") : Gate()
    }

    /** [Gate.Stop.code] of an app that did not save: the user may have it updated all the same. */
    const val SAVE_FAILED = "save_failed"

    private const val NOT_SAVED = "入力中の内容を保存できませんでした"

    private fun notSaved(detail: String) = Gate.Stop(SAVE_FAILED, NOT_SAVED, detail)

    fun gate(entry: Catalog.Entry, answer: Answer): Gate = when (answer) {
        // Not running, or a version without the mechanism: installed as before
        Answer.Ready, Answer.NotRunning, Answer.Unsupported -> Gate.Go
        is Answer.Confirm -> Gate.Ask(
            AppWork(entry.id, entry.name, answer.status.work.map { it.label }, answer.status.mark),
        )
        // Its own update button is saving now
        Answer.Busy -> Gate.Stop("busy", "このアプリのインストールを実行中です")
        Answer.NoReply -> notSaved("no answer")
        is Answer.Failed -> notSaved(answer.message)
        is Answer.Running -> notSaved("answered with a status")
    }

    /**
     * Whether an app that asked for its own update is opened again afterwards: not one that was closed meanwhile, nor
     * one that says its window is not on screen. An app without the mechanism cannot say: it is opened.
     */
    fun reopen(answer: Answer): Boolean =
        answer != Answer.NotRunning && !(answer is Answer.Running && !answer.status.windowVisible)
}
