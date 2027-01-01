package dev.pinohub.proto;

import android.content.Context;
import android.graphics.PixelFormat;
import android.hardware.display.DisplayManager;
import android.os.Handler;
import android.os.HandlerThread;
import android.os.Looper;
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
 * The same edge strips as {@link Strips}, but owned by the shell process. Shell holds INTERNAL_SYSTEM_WINDOW: a system
 * window type can be above the status bar, apps cannot hide it, and the app needs no overlay permission.
 */
final class ShellStrips {
    private final List<View> shown = new ArrayList<>();
    private Handler handler;
    private Context shell;

    /** Must be called on the main thread: ActivityThread wants the main looper. */
    ShellStrips() {
        try {
            Looper.prepareMainLooper();
            Class<?> type = Class.forName("android.app.ActivityThread");
            Object thread = type.getMethod("systemMain").invoke(null);
            Context system = (Context) type.getMethod("getSystemContext").invoke(thread);
            shell = system.createPackageContext("com.android.shell", 0);
            HandlerThread windows = new HandlerThread("windows");
            windows.start();
            handler = new Handler(windows.getLooper());
        } catch (Exception e) {
            report("no context: " + e);
        }
    }

    void show(int type, int width, boolean visible) {
        run(() -> {
            hideNow();
            Display display = shell.getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
            // not createWindowContext: that needs a process the activity manager knows ("Unknown pid")
            Context context = shell.createDisplayContext(display);
            WindowManager windows = context.getSystemService(WindowManager.class);
            add(context, windows, type, "left", Gravity.LEFT, width, LayoutParams.MATCH_PARENT, visible);
            add(context, windows, type, "right", Gravity.RIGHT, width, LayoutParams.MATCH_PARENT, visible);
            add(context, windows, type, "top", Gravity.TOP, LayoutParams.MATCH_PARENT, width, visible);
            add(context, windows, type, "bottom", Gravity.BOTTOM, LayoutParams.MATCH_PARENT, width, visible);
            report("shown type " + type);
        });
    }

    void hide() {
        run(this::hideNow);
    }

    private void run(Runnable task) {
        if (handler == null) {
            report("not available");
            return;
        }
        handler.post(() -> {
            try {
                task.run();
            } catch (RuntimeException e) {
                report("failed: " + Log.getStackTraceString(e));
            }
        });
    }

    private void hideNow() {
        for (View view : shown) {
            view.getContext().getSystemService(WindowManager.class).removeViewImmediate(view);
        }
        shown.clear();
    }

    private void add(Context context, WindowManager windows, int type, String edge, int gravity, int width,
            int height, boolean visible) {
        View view = new View(context) {
            @Override
            public boolean onHoverEvent(MotionEvent event) {
                report("shellstrip " + edge + " " + MotionEvent.actionToString(event.getActionMasked())
                        + " raw=" + event.getRawX() + "," + event.getRawY());
                return true;
            }
        };
        if (visible) {
            view.setBackgroundColor(0xff0000ff);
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
    }

    private static void report(String text) {
        Log.i(ProbeActivity.TAG, text);
        System.out.println(text);
    }
}
