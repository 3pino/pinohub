package dev.pinohub.app

import android.app.Application
import android.content.ComponentName
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.startup.InitializationProvider

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // The screen runs in its own process (":ui"). androidx.startup's provider, which starts
    // ProcessLifecycleOwner among others, belongs to the app's default process only. Without it,
    // the owner never starts here, Tauri's Rust never gets its "first activity created", and the
    // screen stays blank (the app froze at launch). Run the provider's own start here.
    if (Application.getProcessName() != packageName) {
      val info = packageManager.getProviderInfo(ComponentName(this, InitializationProvider::class.java), 0)
      InitializationProvider().attachInfo(applicationContext, info)
    }
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
