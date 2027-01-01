package dev.pinohub.hub.tunnel

data class TunnelOptions(
    /** Tailscale auth key (tskey-...). Empty: sign in through the link the core sends. */
    val authKey: String = "",
    /** Node name on the tailnet. Empty: pinohub-<device model>. */
    val hostname: String = "",
    /** Custom control server (Headscale). Empty: Tailscale's. */
    val controlUrl: String = "",
    /**
     * AdGuard is the VPN and sends traffic to the local proxy. When false (or AdGuard is not
     * installed), pinohub is the VPN itself (see [ConfigBuilder]).
     */
    val useAdguard: Boolean = true,
    val proxyPort: Int = 1081,
    val exitEnabled: Boolean = true,
    /** The exit: AdGuard VPN in SOCKS5 mode listens on 127.0.0.1:1080. */
    val exitHost: String = "127.0.0.1",
    val exitPort: Int = 1080,
    /** AdGuard VPN's SOCKS5 mode asks for a username and password. */
    val exitUser: String = "",
    val exitPassword: String = "",
    /** auto | stock | derp | relaxed (see core/patches/sing-box-lx). */
    val powerMode: String = "auto",
    /** Domains (and their subdomains) that bypass the exit, one per line; `#` starts a comment. */
    val excludedDomains: String = "",
) {
    fun excludedDomainList(): List<String> = parseDomains(excludedDomains)

    val ownVpn: Boolean get() = !useAdguard

    /**
     * The options as the core uses them: a companion app that is not installed is not used.
     * Both are optional; without AdGuard pinohub is the VPN, without AdGuard VPN traffic goes out directly.
     */
    fun effective(adguardInstalled: Boolean, adguardVpnInstalled: Boolean): TunnelOptions =
        copy(useAdguard = useAdguard && adguardInstalled, exitEnabled = exitEnabled && adguardVpnInstalled)

    companion object {
        val POWER_MODES = listOf("auto", "stock", "derp", "relaxed")

        fun parseDomains(text: String): List<String> =
            text.lines()
                .map { it.trim().trimStart('.').lowercase() }
                .filter { it.isNotEmpty() && !it.startsWith("#") }
                .distinct()
    }
}
