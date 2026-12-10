package dev.pinohub.hub.tunnel

import org.junit.Assert.assertEquals
import org.junit.Test

class TunnelOptionsTest {
    @Test
    fun parseDomainsTrimsLowercasesAndDropsComments() {
        assertEquals(
            listOf("example.com", "sub.example.org"),
            TunnelOptions.parseDomains("  .EXAMPLE.com \n#x\n\nsub.example.org\nexample.com"),
        )
    }
}
