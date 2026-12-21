package dev.pinohub.hub.copy

import android.accessibilityservice.AccessibilityService
import android.content.Intent
import android.graphics.Rect
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import dev.pinohub.hub.Hub

/**
 * The copy button's accessibility service (development/push.md, "Android でコピーしたもの"). Android does not let an
 * app in the background read the clipboard, so a tap on something named 「コピー」 shows Pinohub's button where it
 * was ([CopyButton]); tapping the button brings Pinohub to the front for a moment, which reads the clipboard and
 * sends it ([CopySendActivity]). It also sees which app comes to the front, for the pause ([CopyPause]).
 *
 * Reads only the tapped thing's own text; nothing is kept or sent until the button is tapped.
 */
class CopyService : AccessibilityService() {
    override fun onServiceConnected() {
        super.onServiceConnected()
        Hub.init(this)
        PauseApps.refreshIfStale(this)
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) {
        event ?: return
        val pkg = event.packageName?.toString() ?: return
        if (pkg == packageName) return
        when (event.eventType) {
            AccessibilityEvent.TYPE_WINDOW_STATE_CHANGED -> {
                PauseApps.refreshIfStale(this)
                CopyPause.onForeground(this, pkg)
            }
            AccessibilityEvent.TYPE_VIEW_CLICKED -> {
                val source = event.source
                if (!isCopy(event, source)) return
                val bounds = source?.let { node -> Rect().also { node.getBoundsInScreen(it) } }?.takeIf { !it.isEmpty }
                CopyButton.show(this, bounds)
            }
        }
    }

    /** The tapped thing's text, its description, or its children's text names a copy. */
    private fun isCopy(event: AccessibilityEvent, source: AccessibilityNodeInfo?): Boolean {
        if (event.text.any { CopyRules.isCopyLabel(it) } || CopyRules.isCopyLabel(event.contentDescription)) return true
        source ?: return false
        if (CopyRules.isCopyLabel(source.text) || CopyRules.isCopyLabel(source.contentDescription)) return true
        for (i in 0 until minOf(source.childCount, 4)) {
            val child = source.getChild(i) ?: continue
            if (CopyRules.isCopyLabel(child.text) || CopyRules.isCopyLabel(child.contentDescription)) return true
        }
        return false
    }

    override fun onInterrupt() {}

    override fun onUnbind(intent: Intent?): Boolean {
        CopyButton.hide()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        CopyButton.hide()
        super.onDestroy()
    }
}
