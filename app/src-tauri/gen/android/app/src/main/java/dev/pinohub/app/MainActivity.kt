package dev.pinohub.app

import android.app.Application
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.lifecycle.ProcessLifecycleInitializer

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // The screen runs in its own process (":ui"). androidx.startup's provider, which starts
    // ProcessLifecycleOwner, belongs to the app's default process only. Without this, the
    // owner never starts there, Tauri's Rust never gets its "first activity created", and the
    // screen stays blank (the app froze at launch).
    if (Application.getProcessName() != packageName) {
      ProcessLifecycleInitializer().create(applicationContext)
    }
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
