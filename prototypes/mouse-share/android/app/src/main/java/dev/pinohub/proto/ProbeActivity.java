package dev.pinohub.proto;

import android.app.Activity;
import android.content.Intent;
import android.content.res.Configuration;
import android.hardware.input.InputManager;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.text.Editable;
import android.text.TextWatcher;
import android.util.Log;
import android.view.InputDevice;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.widget.EditText;
import android.widget.TextView;

/**
 * Logs what reaches an app from the virtual mouse and keyboard. Extras: {@code edit} shows a text field (to try an
 * IME), {@code immersive} hides the system bars, {@code strips} puts the edge strips (with {@code width},
 * {@code visible} and the window {@code type}).
 */
public final class ProbeActivity extends Activity implements InputManager.InputDeviceListener {
    static final String TAG = "PHPROBE";
    private static int created;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        Log.i(TAG, "onCreate #" + ++created);
        apply(getIntent());
        getSystemService(InputManager.class).registerInputDeviceListener(this, new Handler(Looper.getMainLooper()));
        for (int id : InputDevice.getDeviceIds()) {
            describe("present", id);
        }
    }

    @Override
    protected void onDestroy() {
        getSystemService(InputManager.class).unregisterInputDeviceListener(this);
        Log.i(TAG, "onDestroy");
        super.onDestroy();
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        apply(intent);
    }

    private void apply(Intent intent) {
        if (intent.getBooleanExtra("edit", false)) {
            EditText field = new EditText(this);
            field.addTextChangedListener(new TextWatcher() {
                @Override
                public void beforeTextChanged(CharSequence s, int start, int count, int after) {
                }

                @Override
                public void onTextChanged(CharSequence s, int start, int before, int count) {
                }

                @Override
                public void afterTextChanged(Editable s) {
                    Log.i(TAG, "text [" + s + "]");
                }
            });
            setContentView(field);
            field.requestFocus();
        } else {
            TextView view = new TextView(this);
            view.setText("probe");
            view.setFocusable(true);
            view.setFocusableInTouchMode(true);
            setContentView(view);
            view.requestFocus();
        }
        if (intent.getBooleanExtra("immersive", false)) {
            getWindow().getDecorView().post(
                    () -> getWindow().getInsetsController().hide(WindowInsets.Type.systemBars()));
        }
        if (intent.hasExtra("strips")) {
            if (intent.getBooleanExtra("strips", false)) {
                Strips.show(getApplicationContext(), intent.getIntExtra("width", 1),
                        intent.getBooleanExtra("visible", false),
                        intent.getIntExtra("type", WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY));
            } else {
                Strips.hide(getApplicationContext());
            }
        }
    }

    private void describe(String what, int id) {
        InputDevice device = InputDevice.getDevice(id);
        if (device == null) {
            Log.i(TAG, "device " + what + " " + id);
            return;
        }
        Log.i(TAG, "device " + what + " " + id + " name=" + device.getName() + " vendor=" + device.getVendorId()
                + " product=" + device.getProductId() + " sources=0x" + Integer.toHexString(device.getSources())
                + " keyboardType=" + device.getKeyboardType());
    }

    @Override
    public void onInputDeviceAdded(int id) {
        describe("added", id);
    }

    @Override
    public void onInputDeviceRemoved(int id) {
        Log.i(TAG, "device removed " + id);
    }

    @Override
    public void onInputDeviceChanged(int id) {
        describe("changed", id);
    }

    @Override
    public void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        Log.i(TAG, "onConfigurationChanged");
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        int unicode = event.getUnicodeChar(event.getMetaState());
        Log.i(TAG, "key " + (event.getAction() == KeyEvent.ACTION_DOWN ? "down " : "up ")
                + KeyEvent.keyCodeToString(event.getKeyCode()) + " scan=" + event.getScanCode()
                + " char=" + (unicode == 0 ? "-" : String.valueOf((char) unicode))
                + " meta=0x" + Integer.toHexString(event.getMetaState()) + " device=" + event.getDeviceId());
        if (getIntent().getBooleanExtra("edit", false)) {
            return super.dispatchKeyEvent(event);
        }
        return true;
    }

    @Override
    public boolean dispatchGenericMotionEvent(MotionEvent event) {
        Log.i(TAG, "motion " + MotionEvent.actionToString(event.getActionMasked()) + " raw=" + event.getRawX()
                + "," + event.getRawY() + " buttons=" + event.getButtonState()
                + " vscroll=" + event.getAxisValue(MotionEvent.AXIS_VSCROLL)
                + " source=0x" + Integer.toHexString(event.getSource()));
        return super.dispatchGenericMotionEvent(event);
    }

    @Override
    public boolean dispatchTouchEvent(MotionEvent event) {
        Log.i(TAG, "touch " + MotionEvent.actionToString(event.getActionMasked()) + " raw=" + event.getRawX()
                + "," + event.getRawY() + " buttons=" + event.getButtonState()
                + " source=0x" + Integer.toHexString(event.getSource()));
        return super.dispatchTouchEvent(event);
    }
}
