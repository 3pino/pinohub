package dev.pinohub.hub.share

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ShareRulesTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun no_address_means_no_rule() {
        assertEquals(0, JSONObject(ShareRules.json(emptyList())).getJSONArray("rules").length())
    }

    @Test
    fun the_port_is_for_the_approved_addresses() {
        val file = File(folder.root, "allow.json")
        ShareRules.write(file, listOf("fd7a::2", "100.64.0.2"))
        val rule = JSONObject(file.readText()).getJSONArray("rules").getJSONObject(0).getJSONArray("rules")
        assertEquals(27824, rule.getJSONObject(0).getJSONArray("port").getInt(0))
        val sources = rule.getJSONObject(1).getJSONArray("source_ip_cidr")
        assertEquals("100.64.0.2/32", sources.getString(0))
        assertEquals("fd7a::2/128", sources.getString(1))
    }
}
