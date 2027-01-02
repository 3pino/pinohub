package dev.pinohub.hub.share

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** The system only reads the metadata of this receiver (the keyboard layouts). */
class KeyboardLayouts : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) = Unit
}
