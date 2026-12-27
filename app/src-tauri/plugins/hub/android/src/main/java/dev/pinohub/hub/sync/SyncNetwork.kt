package dev.pinohub.hub.sync

import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.Looper

/**
 * The device's physical default network (never a VPN: a VPN says nothing sure of whether its traffic is metered):
 * whether it is metered, and that it changed.
 */
internal class SyncNetwork(private val connectivity: ConnectivityManager, private val onChange: () -> Unit) {
    @Volatile
    private var current: Pair<Network, Boolean>? = null

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) {
            val now = network to !caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
            // Also told on every change of the signal: only a new network or a new answer counts
            if (now == current) return
            current = now
            onChange()
        }

        override fun onLost(network: Network) {
            if (current?.first == network) current = null
        }
    }

    fun start() {
        val request = NetworkRequest.Builder()
            .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
            .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
            .build()
        val main = Handler(Looper.getMainLooper())
        if (Build.VERSION.SDK_INT >= 31) {
            connectivity.registerBestMatchingNetworkCallback(request, callback, main)
        } else {
            connectivity.requestNetwork(request, callback, main)
        }
    }

    /** Not told yet, or without a network: what the system says of the active one, which errs towards metered. */
    fun metered(): Boolean = current?.second ?: connectivity.isActiveNetworkMetered
}
