package dev.pinohub.hub.permissions

import android.content.Context
import android.os.Build
import dev.pinohub.hub.copy.CopyRules
import dev.pinohub.hub.copy.CopySettings
import dev.pinohub.hub.share.ShareApprovals
import dev.pinohub.hub.tunnel.TunnelSettings
import dev.threepino.shizuku.PermissionWatch.Watched

/** The names are the ones the settings screen calls the settings by and the notice lists. */
object PermissionNeeds {
    data class State(
        val onboarded: Boolean,
        /** The service should run: started and not stopped, or started with the device. */
        val serviceWanted: Boolean,
        /** Pinohub is the VPN itself (no AdGuard in front of it) and the service should run. */
        val vpn: Boolean,
        val copy: Boolean,
        val sdk: Int,
        /** Another device may control this one with its mouse and keyboard. */
        val share: Boolean = false,
    )

    fun of(state: State): List<Watched> = buildList {
        // Android 12 and earlier have nothing to ask for; turned off by hand it is told all the same
        if (state.onboarded) add(Watched("notifications", "通知"))
        if (state.onboarded && state.serviceWanted) add(Watched("battery", "電池の最適化から除外"))
        // The settings' copy in the shared storage (Android 11 and later)
        if (state.onboarded && state.sdk >= 30) add(Watched("all_files", "すべてのファイルへのアクセス"))
        if (state.vpn) add(Watched("vpn", "VPN の利用"))
        if (state.copy || state.share) {
            add(Watched(CopyRules.OVERLAY_ITEM, "他のアプリの上に重ねて表示"))
            add(Watched("shizuku", "Shizuku の許可"))
        }
    }

    fun items(ctx: Context): List<Watched> {
        val s = TunnelSettings(ctx)
        val serviceWanted = s.wantRunning || s.startOnBoot
        return of(
            State(
                onboarded = s.onboarded,
                serviceWanted = serviceWanted,
                vpn = s.wantRunning && s.effectiveOptions.ownVpn,
                copy = CopySettings(ctx).wanted,
                sdk = Build.VERSION.SDK_INT,
                share = ShareApprovals(ShareApprovals.file(ctx)).all().isNotEmpty(),
            ),
        )
    }
}
