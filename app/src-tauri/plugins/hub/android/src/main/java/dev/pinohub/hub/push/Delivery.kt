package dev.pinohub.hub.push

import android.content.Context
import android.content.Intent
import dev.pinohub.hub.installer.ApkCheck
import dev.pinohub.hub.installer.Catalog

/**
 * Hands a message from the server to its app. pinohub's own (`pinohub`: clips, tests) are shown
 * here; the others go to the catalog app of that name as an explicit broadcast, only when the
 * installed app is signed with the catalog's certificate.
 *
 * The app's receiver must be protected with [PERMISSION] (signature level, declared by pinohub),
 * so that only pinohub can send to it:
 *
 *   <receiver android:name=".PushReceiver" android:exported="true"
 *       android:permission="dev.pinohub.permission.DELIVER">
 *     <intent-filter><action android:name="dev.pinohub.action.PUSH" /></intent-filter>
 *   </receiver>
 *
 * Extras: `v` (the interface's version, link/Link.kt), `app`, `seq` (Long), `at` (Long, ms), `data` (the JSON as a string).
 */
object Delivery {
    const val ACTION = "dev.pinohub.action.PUSH"
    const val PERMISSION = "dev.pinohub.permission.DELIVER"
    const val OWN_APP = "pinohub"
    private const val OFFSAVE = "offsave"

    /** What happened, for the log. */
    fun deliver(ctx: Context, m: PushProtocol.Incoming.Msg): String {
        if (m.app == OWN_APP) return Messages.handle(ctx, m)
        // Offsave's list of the apps to pause for may have changed: the copy button reads it again
        if (m.app == OFFSAVE) dev.pinohub.hub.copy.PauseApps.markStale(ctx)
        val entry = Catalog.byId(m.app) ?: return "unknown app"
        if (entry.id == OWN_APP) return "unknown app"
        val certs = ApkCheck.installedCerts(ctx, entry.pkg)
        if (certs.isEmpty()) return "not installed"
        if (entry.certSha256 !in certs) return "signed by someone else: not delivered"
        val intent = Intent(ACTION)
            .setPackage(entry.pkg)
            .addFlags(Intent.FLAG_INCLUDE_STOPPED_PACKAGES or Intent.FLAG_RECEIVER_FOREGROUND)
            .putExtra("v", dev.pinohub.hub.link.Link.VERSION)
            .putExtra("app", m.app)
            .putExtra("seq", m.seq)
            .putExtra("at", m.at)
            .putExtra("data", m.data.toString())
        // Android 14+: the receiver checks the sender, which it can see only if we allow it
        dev.pinohub.hub.link.Link.send(ctx, intent)
        return "sent to ${entry.pkg}"
    }
}
