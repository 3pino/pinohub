package dev.pinohub.proto;

import android.content.Context;
import android.graphics.PixelFormat;
import android.hardware.display.DisplayManager;
import android.util.Log;
import android.view.Display;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;
import android.view.WindowManager.LayoutParams;

import java.util.ArrayList;
import java.util.List;

/**
 * A thin window on each edge of the screen, which logs the mouse pointer reaching it. The type is an overlay
 * (2038, under the status bar) or a system type, which needs INTERNAL_SYSTEM_WINDOW (2015 is above the bars).
 */
final class Strips {
    private static final List<View> shown = new ArrayList<>();

    static void show(Context app, int width, boolean visible, int type) {
        hide(app);
        try {
            Display display = app.getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
            Context context = app.createWindowContext(display, type, null);
            WindowManager windows = context.getSystemService(WindowManager.class);
            add(context, windows, type, "left", Gravity.LEFT, width, LayoutParams.MATCH_PARENT, visible);
            add(context, windows, type, "right", Gravity.RIGHT, width, LayoutParams.MATCH_PARENT, visible);
            add(context, windows, type, "top", Gravity.TOP, LayoutParams.MATCH_PARENT, width, visible);
            add(context, windows, type, "bottom", Gravity.BOTTOM, LayoutParams.MATCH_PARENT, width, visible);
            Log.i(ProbeActivity.TAG, "strips shown, type " + type);
        } catch (RuntimeException e) {
            Log.i(ProbeActivity.TAG, "strips failed, type " + type + ": " + e);
        }
    }

    static void hide(Context app) {
        for (View view : shown) {
            view.getContext().getSystemService(WindowManager.class).removeViewImmediate(view);
        }
        shown.clear();
    }

    private static void add(Context context, WindowManager windows, int type, String edge, int gravity, int width,
            int height, boolean visible) {
        View view = new View(context) {
            @Override
            public boolean onHoverEvent(MotionEvent event) {
                Log.i(ProbeActivity.TAG, "strip " + edge + " " + MotionEvent.actionToString(event.getActionMasked())
                        + " raw=" + event.getRawX() + "," + event.getRawY());
                return true;
            }
        };
        if (visible) {
            view.setBackgroundColor(0xffff0000);
        }
        LayoutParams params = new LayoutParams(width, height, type,
                LayoutParams.FLAG_NOT_FOCUSABLE | LayoutParams.FLAG_LAYOUT_IN_SCREEN
                        | LayoutParams.FLAG_LAYOUT_NO_LIMITS,
                PixelFormat.TRANSLUCENT);
        params.gravity = gravity;
        params.setFitInsetsTypes(0);
        params.layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS;
        windows.addView(view, params);
        shown.add(view);
        view.postDelayed(() -> {
            int[] at = new int[2];
            view.getLocationOnScreen(at);
            Log.i(ProbeActivity.TAG, "strip " + edge + " placed at " + at[0] + "," + at[1] + " size "
                    + view.getWidth() + "x" + view.getHeight());
        }, 500);
    }
}
