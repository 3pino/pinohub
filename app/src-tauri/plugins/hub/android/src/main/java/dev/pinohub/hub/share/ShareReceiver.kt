package dev.pinohub.hub.share

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** The buttons of the notifications of sharing. */
class ShareReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val cert = intent.getStringExtra(CERT) ?: return
        when (intent.action) {
            ALLOW -> ShareHub.answer(context, cert, true)
            DENY -> ShareHub.answer(context, cert, false)
            REVOKE -> ShareHub.revoke(context, cert)
        }
    }

    companion object {
        private const val ALLOW = "dev.pinohub.share.ALLOW"
        private const val DENY = "dev.pinohub.share.DENY"
        private const val REVOKE = "dev.pinohub.share.REVOKE"
        private const val CERT = "cert"

        private fun intent(ctx: Context, action: String, cert: String): PendingIntent = PendingIntent.getBroadcast(
            ctx,
            cert.hashCode(),
            Intent(ctx, ShareReceiver::class.java).setAction(action).putExtra(CERT, cert),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        fun allow(ctx: Context, cert: String) = intent(ctx, ALLOW, cert)

        fun deny(ctx: Context, cert: String) = intent(ctx, DENY, cert)

        fun revoke(ctx: Context, cert: String) = intent(ctx, REVOKE, cert)
    }
}
