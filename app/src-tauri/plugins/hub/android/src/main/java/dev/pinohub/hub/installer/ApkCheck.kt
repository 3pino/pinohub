package dev.pinohub.hub.installer

import android.content.Context
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.content.pm.Signature
import android.os.Build
import java.io.File
import java.security.MessageDigest

/** What an APK file is, read by Android itself (package name, version, signers). */
object ApkCheck {
    data class Info(val pkg: String, val versionName: String, val versionCode: Long, val certs: List<String>)

    fun read(ctx: Context, apk: File): Info? {
        val pm = ctx.packageManager
        val info: PackageInfo = if (Build.VERSION.SDK_INT >= 33) {
            pm.getPackageArchiveInfo(apk.path, PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.getPackageArchiveInfo(apk.path, PackageManager.GET_SIGNING_CERTIFICATES)
        } ?: return null
        return Info(info.packageName, info.versionName ?: "", code(info), certs(info))
    }

    private fun code(info: PackageInfo): Long = if (Build.VERSION.SDK_INT >= 28) {
        info.longVersionCode
    } else {
        @Suppress("DEPRECATION")
        info.versionCode.toLong()
    }

    /** An installed package; null when it is not installed. */
    fun installed(ctx: Context, pkg: String): Info? = runCatching {
        val pm = ctx.packageManager
        val info = if (Build.VERSION.SDK_INT >= 33) {
            pm.getPackageInfo(pkg, PackageManager.PackageInfoFlags.of(PackageManager.GET_SIGNING_CERTIFICATES.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.getPackageInfo(pkg, PackageManager.GET_SIGNING_CERTIFICATES)
        }
        Info(info.packageName, info.versionName ?: "", code(info), certs(info))
    }.getOrNull()

    /** The signers of an installed package; empty when it is not installed. */
    fun installedCerts(ctx: Context, pkg: String): List<String> = installed(ctx, pkg)?.certs ?: emptyList()

    private fun certs(info: PackageInfo): List<String> {
        val s = info.signingInfo ?: return emptyList()
        val sigs: Array<Signature> = if (s.hasMultipleSigners()) s.apkContentsSigners else s.signingCertificateHistory
        return sigs.map { sha256(it.toByteArray()) }
    }

    fun sha256(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
