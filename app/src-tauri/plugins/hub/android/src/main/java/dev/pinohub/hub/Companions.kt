package dev.pinohub.hub

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build

/**
 * The apps pinohub works with but does not replace: AdGuard (the VPN that filters and points
 * at pinohub's proxy) and AdGuard VPN (the exit). Both are optional (TunnelOptions.effective).
 * Their settings stay in their own apps, so
 * pinohub only tells whether they are there and opens them.
 */
object Companions {
    const val ADGUARD = "com.adguard.android"
    const val ADGUARD_VPN = "com.adguard.vpn"

    /** Not needed any more (pinohub is the tailnet node); a check warns when it is installed. */
    const val TAILSCALE = "com.tailscale.ipn"

    data class App(val id: String, val pkg: String, val name: String, val downloadUrl: String)

    val APPS = listOf(
        App("adguard", ADGUARD, "AdGuard", "https://adguard.com/adguard-android/overview.html"),
        App("adguardVpn", ADGUARD_VPN, "AdGuard VPN", "https://adguard-vpn.com/android/overview.html"),
    )

    fun byId(id: String): App? = APPS.find { it.id == id }

    fun installed(ctx: Context, pkg: String): Boolean = versionName(ctx, pkg) != null

    /** The installed version, or null when the app is not installed. */
    fun versionName(ctx: Context, pkg: String): String? = runCatching {
        val info = if (Build.VERSION.SDK_INT >= 33) {
            ctx.packageManager.getPackageInfo(pkg, PackageManager.PackageInfoFlags.of(0))
        } else {
            @Suppress("DEPRECATION")
            ctx.packageManager.getPackageInfo(pkg, 0)
        }
        info.versionName ?: "?"
    }.getOrNull()

    /** Opens the app; false when it is not installed. */
    fun open(ctx: Context, pkg: String): Boolean {
        val intent = ctx.packageManager.getLaunchIntentForPackage(pkg) ?: return false
        ctx.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        return true
    }

    fun openUrl(ctx: Context, url: String) {
        ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
}
