package dev.pinohub.proto;

import android.accessibilityservice.AccessibilityService;
import android.view.WindowManager.LayoutParams;
import android.view.accessibility.AccessibilityEvent;

/**
 * The strips as an accessibility overlay: above the system bars, and apps cannot hide it. The service asks for nothing
 * of the screen content. Shell can turn it on (secure setting {@code enabled_accessibility_services}).
 */
public final class ProbeService extends AccessibilityService {
    @Override
    protected void onServiceConnected() {
        Strips.show(this, 1, true, LayoutParams.TYPE_ACCESSIBILITY_OVERLAY);
    }

    @Override
    public void onDestroy() {
        Strips.hide();
        super.onDestroy();
    }

    @Override
    public void onAccessibilityEvent(AccessibilityEvent event) {
    }

    @Override
    public void onInterrupt() {
    }
}
