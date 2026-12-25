package dev.pinohub.probe;

import android.app.Activity;
import android.os.Bundle;
import android.util.Log;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsAnimation;
import android.widget.EditText;
import java.util.List;

/** Another app with the keyboard open, in its own process: logs what happens to its focus and its keyboard. */
public class TypingActivity extends Activity {
    private static final String TAG = "CopyProbe";
    private boolean asked;
    private Boolean imeVisible;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        EditText field = new EditText(this);
        setContentView(field);
        field.requestFocus();
        View decor = getWindow().getDecorView();
        decor.setOnApplyWindowInsetsListener((view, insets) -> {
            boolean visible = insets.isVisible(WindowInsets.Type.ime());
            if (imeVisible == null || imeVisible != visible) Log.i(TAG, "typing app: keyboard visible=" + visible);
            imeVisible = visible;
            return view.onApplyWindowInsets(insets);
        });
        decor.setWindowInsetsAnimationCallback(
                new WindowInsetsAnimation.Callback(WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
                    @Override
                    public WindowInsetsAnimation.Bounds onStart(
                            WindowInsetsAnimation animation, WindowInsetsAnimation.Bounds bounds) {
                        if ((animation.getTypeMask() & WindowInsets.Type.ime()) != 0) {
                            Log.i(TAG, "typing app: keyboard animation");
                        }
                        return bounds;
                    }

                    @Override
                    public WindowInsets onProgress(WindowInsets insets, List<WindowInsetsAnimation> running) {
                        return insets;
                    }
                });
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        Log.i(TAG, "typing app: focus=" + hasFocus);
        if (hasFocus && !asked) {
            asked = true;
            getWindow().getInsetsController().show(WindowInsets.Type.ime());
        }
    }
}
