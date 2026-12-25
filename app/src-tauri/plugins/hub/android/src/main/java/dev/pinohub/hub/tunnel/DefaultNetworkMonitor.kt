package dev.pinohub.hub.tunnel

import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.Looper
import dev.pinohub.hub.AppLog
import dev.pinohub.hub.Hub
import io.nekohasekai.libbox.InterfaceUpdateListener
import java.net.NetworkInterface
import java.util.concurrent.Executors

/**
 * Tracks the device's *physical* default network (never a VPN, in particular never
 * AdGuard's) and reports it to the core.
 *
 * The core binds every socket it opens to [defaultNetwork] (see
 * [TunnelPlatform.autoDetectInterfaceControl]), so pinohub's own traffic (Tailscale's
 * DERP/UDP, the hop to AdGuard VPN) never enters AdGuard's tunnel and cannot loop.
 */
object DefaultNetworkMonitor {
    private const val TAG = "HubNet"
    private const val RESET_DEBOUNCE_MS = 1500L

    @Volatile
    var defaultNetwork: Network? = null
        private set

    @Volatile
    private var listener: InterfaceUpdateListener? = null

    @Volatile
    private var lastIfName: String? = null

    private var onSwitch: (() -> Unit)? = null
    private var registered = false
    private val executor = Executors.newSingleThreadExecutor()
    private val main = Handler(Looper.getMainLooper())
    private val resetRunnable = Runnable { runCatching { onSwitch?.invoke() } }

    private val request: NetworkRequest = NetworkRequest.Builder()
        .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_RESTRICTED)
        .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
        .build()

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            defaultNetwork = network
            dispatch(network)
        }

        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            if (network == defaultNetwork) dispatch(network)
        }

        override fun onLost(network: Network) {
            if (network == defaultNetwork) {
                defaultNetwork = null
                dispatch(null)
            }
        }
    }

    /** [onSwitch] runs (debounced) when the default interface changes, e.g. Wi-Fi to LTE. */
    @Synchronized
    fun start(onSwitch: () -> Unit) {
        this.onSwitch = onSwitch
        if (registered) return
        val cm = Hub.connectivity
        defaultNetwork = cm.activeNetwork?.takeUnless { isVpn(it) }
        when {
            Build.VERSION.SDK_INT >= 31 -> cm.registerBestMatchingNetworkCallback(request, callback, main)
            else -> cm.requestNetwork(request, callback, main)
        }
        registered = true
    }

    @Synchronized
    fun stop() {
        if (registered) {
            runCatching { Hub.connectivity.unregisterNetworkCallback(callback) }
            registered = false
        }
        main.removeCallbacks(resetRunnable)
        onSwitch = null
        listener = null
        lastIfName = null
        defaultNetwork = null
    }

    /** Called by the core (a JNI callback): must not throw. */
    fun setListener(l: InterfaceUpdateListener?) {
        listener = l
        if (l != null) notifySync(defaultNetwork, l)
    }

    private fun dispatch(network: Network?) {
        val l = listener ?: return
        executor.execute { notifySync(network, l) }
    }

    private fun notifySync(network: Network?, l: InterfaceUpdateListener) {
        runCatching {
            if (network == null) {
                l.updateDefaultInterface("", -1, false, false)
                return
            }
            val ifName = Hub.connectivity.getLinkProperties(network)?.interfaceName.orEmpty()
            if (ifName.isEmpty()) {
                l.updateDefaultInterface("", -1, false, false)
                return
            }
            // The interface can show up in NetworkInterface a moment after the network.
            repeat(10) {
                val ni = runCatching { NetworkInterface.getByName(ifName) }.getOrNull()
                if (ni != null) {
                    maybeResetOnSwitch(ifName)
                    if (ifName != lastIfName) AppLog.i(TAG, "default interface: $ifName", change = true)
                    lastIfName = ifName
                    l.updateDefaultInterface(ifName, ni.index, isMetered(network), false)
                    return
                }
                Thread.sleep(50)
            }
            l.updateDefaultInterface("", -1, false, false)
        }.onFailure { e ->
            AppLog.e(TAG, "notify failed", e)
            runCatching { l.updateDefaultInterface("", -1, false, false) }
        }
    }

    /** Only on a genuine switch (both names non-empty and different), not on every update. */
    private fun maybeResetOnSwitch(newIfName: String) {
        val prev = lastIfName
        if (prev.isNullOrEmpty() || prev == newIfName) return
        main.removeCallbacks(resetRunnable)
        main.postDelayed(resetRunnable, RESET_DEBOUNCE_MS)
    }

    private fun isMetered(network: Network): Boolean = runCatching {
        Hub.connectivity.getNetworkCapabilities(network)
            ?.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED) == false
    }.getOrDefault(false)

    private fun isVpn(network: Network): Boolean =
        Hub.connectivity.getNetworkCapabilities(network)
            ?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true
}
