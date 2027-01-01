package dev.pinohub.hub.share

import android.content.ComponentName
import android.content.Context
import dev.threepino.shizuku.ShizukuShell

/**
 * Turns [EdgeService] on and off through Shizuku. Only Pinohub's own entry of the list is added or removed: the
 * user's other accessibility services stay as they are.
 */
object AccessibilitySetting {
    private const val LIST = "enabled_accessibility_services"

    /** The list with [component] (`package/class`) once. */
    fun added(list: String, component: String): String = (removed(list, component).split(':') + component)
        .filter { it.isNotEmpty() }
        .joinToString(":")

    /** The list without [component], also when the list writes its class short (`package/.Class`). */
    fun removed(list: String, component: String): String = list.trim().takeIf { it != "null" }.orEmpty()
        .split(':')
        .filter { it.isNotEmpty() && full(it) != full(component) }
        .joinToString(":")

    private fun full(component: String): String {
        val pkg = component.substringBefore('/')
        val name = component.substringAfter('/')
        return if (name.startsWith('.')) "$pkg/$pkg$name" else component
    }

    /** Blocks: call off the main thread. False when Shizuku does not do it. */
    fun set(ctx: Context, on: Boolean): Boolean {
        val component = ComponentName(ctx, EdgeService::class.java).flattenToString()
        val got = ShizukuShell.exec(listOf("settings", "get", "secure", LIST), timeoutSeconds = 5)
        if (!got.ok) return false
        val list = if (on) added(got.output, component) else removed(got.output, component)
        val put = if (list.isEmpty()) {
            ShizukuShell.exec(listOf("settings", "delete", "secure", LIST), timeoutSeconds = 5)
        } else {
            ShizukuShell.exec(listOf("settings", "put", "secure", LIST, list), timeoutSeconds = 5)
        }
        if (!put.ok) return false
        // The system turns this off by itself when the list is empty
        return !on || ShizukuShell.exec(listOf("settings", "put", "secure", "accessibility_enabled", "1"), timeoutSeconds = 5).ok
    }
}
