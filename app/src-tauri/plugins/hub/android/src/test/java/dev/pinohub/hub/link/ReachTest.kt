package dev.pinohub.hub.link

import dev.pinohub.hub.tunnel.CoreState
import dev.pinohub.hub.tunnel.Diagnostics
import org.junit.Assert.assertEquals
import org.junit.Test

class ReachTest {
    private fun peer(name: String, online: Boolean, ip: String, dns: String) =
        Diagnostics.Peer(name, online, "direct", ip, dns)

    private val self = listOf("100.64.0.1", "phone.tail1.ts.net")
    private val peers = listOf(
        peer("Server PC", true, "100.64.0.2", "server.tail1.ts.net"),
        peer("nas", false, "100.64.0.3", "nas.tail1.ts.net"),
    )

    private fun of(url: String) = Reach.serverPeer(url, self, peers)

    @Test
    fun theTailnetFollowsTheCoreThenTailscale() {
        assertEquals("off", Reach.tailnet(CoreState.Stopped, null))
        assertEquals("off", Reach.tailnet(CoreState.Stopping, "Running"))
        assertEquals("starting", Reach.tailnet(CoreState.Starting, null))
        assertEquals("running", Reach.tailnet(CoreState.Running, "Running"))
        assertEquals("login", Reach.tailnet(CoreState.Running, "NeedsLogin"))
        assertEquals("approval", Reach.tailnet(CoreState.Running, "NeedsMachineAuth"))
        assertEquals("starting", Reach.tailnet(CoreState.Running, "Starting"))
        assertEquals("starting", Reach.tailnet(CoreState.Running, ""))
        assertEquals("", Reach.tailnet(CoreState.Running, null))
    }

    @Test
    fun theServersDeviceIsFoundByAddressOrName() {
        assertEquals("online", of("http://server.tail1.ts.net:8100"))
        assertEquals("online", of("http://SERVER.tail1.ts.net.:8100"))
        assertEquals("online", of("http://server:8100"))
        assertEquals("online", of("http://100.64.0.2:8100"))
        assertEquals("offline", of("https://nas.tail1.ts.net"))
        assertEquals("offline", of("http://100.64.0.3:8100"))
        // The server runs on this device
        assertEquals("online", of("http://phone:8100"))
        assertEquals("online", of("http://100.64.0.1:8100"))
    }

    @Test
    fun anythingElseIsUnknown() {
        assertEquals("unknown", of("http://other:8100"))
        // The same short name on another tailnet
        assertEquals("unknown", of("http://server.tail2.ts.net:8100"))
        assertEquals("unknown", of(""))
        assertEquals("unknown", of("not a url"))
    }
}
