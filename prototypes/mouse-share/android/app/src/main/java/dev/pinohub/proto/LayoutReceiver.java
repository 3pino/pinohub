package dev.pinohub.proto;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;

/** Android only reads the keyboard layouts from its metadata; it receives nothing. */
public final class LayoutReceiver extends BroadcastReceiver {
    @Override
    public void onReceive(Context context, Intent intent) {
    }
}
