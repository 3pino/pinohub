package dev.pinohub.hub.tunnel

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.Process
import android.system.OsConstants
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import dev.pinohub.hub.R
import io.nekohasekai.libbox.BridgeOptions
import io.nekohasekai.libbox.BridgeSession
import io.nekohasekai.libbox.ConnectionOwner
import io.nekohasekai.libbox.InterfaceUpdateListener
import io.nekohasekai.libbox.Libbox
import io.nekohasekai.libbox.LocalDNSTransport
import io.nekohasekai.libbox.NeighborUpdateListener
import io.nekohasekai.libbox.NetworkInterfaceIterator
import io.nekohasekai.libbox.Notification
import io.nekohasekai.libbox.PlatformInterface
import io.nekohasekai.libbox.PlatformUser
import io.nekohasekai.libbox.ShellSession
import io.nekohasekai.libbox.StringIterator
import io.nekohasekai.libbox.TunOptions
import io.nekohasekai.libbox.WIFIState
import java.net.Inet6Address
import java.net.InterfaceAddress
import java.net.NetworkInterface
import io.nekohasekai.libbox.NetworkInterface as LibboxNetworkInterface

/**
 * What the core needs from Android. The TUN exists only without AdGuard ([openTun] is the
 * service's). Callbacks run on Go threads: nothing here may throw except where the Java
 * signature declares it (an escaping exception aborts the process).
 */
class TunnelPlatform(
    private val context: Context,
    private val tun: (TunOptions) -> Int,
) : PlatformInterface {

    override fun localDNSTransport(): LocalDNSTransport = LocalResolver

    override fun usePlatformAutoDetectInterfaceControl(): Boolean = true

    /**
     * Every socket the core opens is bound to the physical default network. That bypasses
     * any VPN that is up, AdGuard's included, so pinohub's own traffic cannot loop back
     * through the proxy that points at it. Loopback destinations are unaffected.
     */
    override fun autoDetectInterfaceControl(fd: Int) {
        val network = DefaultNetworkMonitor.defaultNetwork ?: return
        // A VPN that does not allow bypass (AdGuard's) makes this fail with EPERM for every app
        // inside the VPN. Then the socket just uses the default route: that works as long as
        // pinohub is excluded from that VPN (AdGuard: app exclusions), and it is the only way
        // otherwise. Never throw: a failed bind must not fail the connection.
        if (bindDenied) return
        var pfd: ParcelFileDescriptor? = null
        try {
            pfd = ParcelFileDescriptor.fromFd(fd)
            network.bindSocket(pfd.fileDescriptor)
        } catch (e: Exception) {
            if (!bindDenied) {
                bindDenied = true
                AppLog.w(
                    TAG,
                    "cannot bind sockets to the physical network (${e.message}); using the default route. " +
                        "Exclude pinohub from the VPN (AdGuard: app exclusions) to avoid a loop.",
                )
            }
        } finally {
            runCatching { pfd?.close() }
        }
    }

    @Volatile
    private var bindDenied = false

    override fun openTun(options: TunOptions): Int = tun(options)

    override fun findConnectionOwner(
        ipProtocol: Int,
        sourceAddress: String,
        sourcePort: Int,
        destinationAddress: String,
        destinationPort: Int,
    ): ConnectionOwner = ConnectionOwner().apply { userId = Process.INVALID_UID }

    override fun startDefaultInterfaceMonitor(listener: InterfaceUpdateListener) {
        DefaultNetworkMonitor.setListener(listener)
    }

    override fun closeDefaultInterfaceMonitor(listener: InterfaceUpdateListener) {
        DefaultNetworkMonitor.setListener(null)
    }

    override fun getInterfaces(): NetworkInterfaceIterator =
        runCatching { buildInterfaces() }.getOrElse {
            AppLog.w(TAG, "getInterfaces failed: ${it.message}")
            object : NetworkInterfaceIterator {
                override fun hasNext() = false
                override fun next(): LibboxNetworkInterface = LibboxNetworkInterface()
            }
        }

    private fun buildInterfaces(): NetworkInterfaceIterator {
        val cm = Hub.connectivity
        val sysInterfaces = NetworkInterface.getNetworkInterfaces().toList()
        val result = mutableListOf<LibboxNetworkInterface>()
        @Suppress("DEPRECATION")
        for (network in cm.allNetworks) {
            val lp = cm.getLinkProperties(network) ?: continue
            val caps = cm.getNetworkCapabilities(network) ?: continue
            val ni = sysInterfaces.find { it.name == lp.interfaceName } ?: continue
            result.add(
                LibboxNetworkInterface().apply {
                    name = lp.interfaceName
                    dnsServer = StringArray(lp.dnsServers.mapNotNull { it.hostAddress }.iterator())
                    type = when {
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> Libbox.InterfaceTypeWIFI
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> Libbox.InterfaceTypeCellular
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> Libbox.InterfaceTypeEthernet
                        else -> Libbox.InterfaceTypeOther
                    }
                    index = ni.index
                    runCatching { mtu = ni.mtu }
                    addresses = StringArray(ni.interfaceAddresses.map { it.toPrefix() }.iterator())
                    var f = 0
                    if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
                        f = OsConstants.IFF_UP or OsConstants.IFF_RUNNING
                    }
                    if (ni.isLoopback) f = f or OsConstants.IFF_LOOPBACK
                    if (ni.isPointToPoint) f = f or OsConstants.IFF_POINTOPOINT
                    if (ni.supportsMulticast()) f = f or OsConstants.IFF_MULTICAST
                    flags = f
                    metered = !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
                },
            )
        }
        return object : NetworkInterfaceIterator {
            private val it = result.iterator()
            override fun hasNext() = it.hasNext()
            override fun next(): LibboxNetworkInterface = it.next()
        }
    }

    override fun underNetworkExtension(): Boolean = false
    override fun includeAllNetworks(): Boolean = false
    override fun clearDNSCache() {}

    // No `wifi_ssid` rules, so the core never needs the Wi-Fi state (it would need location
    // permission).
    override fun readWIFIState(): WIFIState? = null

    // Tailscale SSH server and shell: not used.
    override fun registerMyInterface(name: String) {}
    override fun usePlatformShell(): Boolean = false
    override fun checkPlatformShell() {}
    override fun lookupUser(username: String): PlatformUser = PlatformUser()
    override fun lookupSFTPServer(): String = ""
    override fun readSystemSSHHostKey(): String = ""
    override fun tailscaleHostname(): String = ""
    override fun openShellSession(
        user: PlatformUser,
        command: String,
        env: StringIterator,
        termType: String,
        width: Int,
        height: Int,
    ): ShellSession = throw UnsupportedOperationException("shell not supported")

    override fun startNeighborMonitor(listener: NeighborUpdateListener) {}
    override fun closeNeighborMonitor(listener: NeighborUpdateListener) {}

    // Platform bridge (L3 forwarding): not used.
    override fun usePlatformBridge(): Boolean = false
    override fun createBridge(options: BridgeOptions): BridgeSession =
        throw UnsupportedOperationException("platform bridge not used")

    /** The core asks the user to do something, typically "open this link to sign in to Tailscale". */
    override fun sendNotification(notification: Notification) {
        runCatching {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(
                    CHANNEL_CORE,
                    context.getString(R.string.pinohub_channel_core),
                    NotificationManager.IMPORTANCE_HIGH,
                ),
            )
            val builder = android.app.Notification.Builder(context, CHANNEL_CORE)
                .setSmallIcon(R.drawable.pinohub_ic_stat)
                .setContentTitle(notification.title)
                .setContentText(notification.body.ifBlank { notification.subtitle })
                .setAutoCancel(true)
            if (notification.openURL.isNotBlank()) {
                val intent = Intent(Intent.ACTION_VIEW, Uri.parse(notification.openURL))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                builder.setContentIntent(
                    PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT),
                )
            }
            nm.notify(NOTIFICATION_BASE + notification.typeID, builder.build())
        }.onSuccess {
            AppLog.i(TAG, "core notification: ${notification.title} / ${notification.body} / url=${notification.openURL}")
        }.onFailure { AppLog.e(TAG, "sendNotification failed", it) }
    }

    override fun cancelNotification(identifier: String, typeID: Int) {
        runCatching {
            context.getSystemService(NotificationManager::class.java).cancel(NOTIFICATION_BASE + typeID)
        }
    }

    private class StringArray(private val iter: Iterator<String>) : StringIterator {
        override fun hasNext() = iter.hasNext()
        override fun len(): Int = 0

        // Go-side Next() has no error return: never throw from here.
        override fun next(): String = if (iter.hasNext()) iter.next() else ""
    }

    companion object {
        private const val TAG = "HubPlatform"
        private const val CHANNEL_CORE = "pinohub-core"

        /** Keeps the core's notification ids apart from the service's own. */
        private const val NOTIFICATION_BASE = 1000
    }
}

private fun InterfaceAddress.toPrefix(): String =
    if (address is Inet6Address) {
        "${Inet6Address.getByAddress(address.address).hostAddress}/$networkPrefixLength"
    } else {
        "${address.hostAddress}/$networkPrefixLength"
    }
