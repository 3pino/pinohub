package dev.pinohub.other;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.util.Log;

/** Another app: puts the given text on the clipboard once it is in front. */
public class CopyActivity extends Activity {
    private boolean copied;

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        String text = getIntent().getStringExtra("text");
        if (!hasFocus || copied || text == null) return;
        copied = true;
        getWindow().getDecorView().postDelayed(() -> {
            getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("other", text));
            Log.i("CopyProbe", "other app copied " + text);
        }, 500);
    }
}
