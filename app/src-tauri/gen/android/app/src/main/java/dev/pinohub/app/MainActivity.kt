package dev.pinohub.app

import android.app.ActivityManager
import android.app.Application
import android.content.ComponentName
import android.content.Intent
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
    if (savedInstanceState == null) returnToExtraScreen(intent)
  }

  override fun onNewIntent(intent: Intent) {
    // Kept as the activity's intent: a tap on a permission notice after the process was ended arrives here before the
    // plugins are loaded, and they read it later
    setIntent(intent)
    super.onNewIntent(intent)
    returnToExtraScreen(intent)
  }

  /**
   * Pinohub's icon, while this device is a PC's extra screen behind another app: back to that screen
   * (development/display.md). Only the launcher's start does it (it alone resets the task): a
   * notification or a share still opens this screen. Back on the extra screen ends it.
   */
  private fun returnToExtraScreen(intent: Intent) {
    if (intent.action != Intent.ACTION_MAIN || intent.flags and Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED == 0) return
    val screen = getSystemService(ActivityManager::class.java).appTasks.firstOrNull {
      runCatching { it.taskInfo?.baseIntent?.component?.className }.getOrNull() == EXTRA_SCREEN
    }
    runCatching { screen?.moveToFront() }
  }

  private companion object {
    /** By name: the class is the core's process's. */
    const val EXTRA_SCREEN = "dev.pinohub.hub.display.DisplayActivity"
  }
}
