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
 * pinohub only tells whether they are there, opens them, and installs and updates them.
 * Shizuku, which the installs go through, is updated too ([UPDATABLE]).
 */
object Companions {
    const val ADGUARD = "com.adguard.android"
    const val ADGUARD_VPN = "com.adguard.vpn"

    /** Not needed beside pinohub, which is the tailnet node; a check warns when it is installed. */
    const val TAILSCALE = "com.tailscale.ipn"

    /**
     * [apkUrl]: the official APK (the links on adguard.com / adguard-vpn.com), installed and
     * updated through Shizuku. It redirects to [apkHosts]; the APK must be signed with [certSha256].
     */
    data class App(
        val id: String,
        val pkg: String,
        val name: String,
        val downloadUrl: String,
        val apkUrl: String,
        val apkHosts: Set<String>,
        val certSha256: String,
    )

    val APPS = listOf(
        App(
            "adguard", ADGUARD, "AdGuard", "https://adguard.com/adguard-android/overview.html",
            "https://agrd.io/apk", setOf("agrd.io", "static.adtidy.org"),
            "bdcc3c69c26d4627773ae6d7e7e5b2c89e94ed8dc02261525ff80ac4c9412db7",
        ),
        App(
            "adguardVpn", ADGUARD_VPN, "AdGuard VPN", "https://adguard-vpn.com/android/overview.html",
            "https://agrd.io/android_vpn_apk", setOf("agrd.io", "static.adtidy.net"),
            "d2a1529cdff93bef67e50259326f248f82f0e0bc8443e714eedb87a05aca2415",
        ),
    )

    fun byId(id: String): App? = APPS.find { it.id == id }

    /** Where a newer version comes from: the vendor's own distribution. */
    sealed class Source {
        /** The official download link ([App.apkUrl]). It publishes no version: the APK's manifest is read. */
        data class Link(val url: String, val hosts: Set<String>) : Source()

        /** The GitHub releases of [repo]: the latest one's tag, and its `-release.apk`. */
        data class Releases(val repo: String) : Source()
    }

    data class Updatable(val id: String, val pkg: String, val name: String, val certSha256: String, val source: Source)

    /**
     * What the apps screen updates (installer/CompanionUpdates.kt). An installed app with another signer (another
     * store's build, or a fork such as Shizuku-Next) cannot be replaced by these, and is offered nothing.
     */
    val UPDATABLE: List<Updatable> = listOf(
        Updatable(
            "shizuku", "moe.shizuku.privileged.api", "Shizuku",
            "268b5590e868fb08bae7e0ac413564cd1ff88f5ccff74af9dbd0dc918e30db30", Source.Releases("RikkaApps/Shizuku"),
        ),
    ) + APPS.map { Updatable(it.id, it.pkg, it.name, it.certSha256, Source.Link(it.apkUrl, it.apkHosts)) }

    fun updatable(id: String): Updatable? = UPDATABLE.find { it.id == id }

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
