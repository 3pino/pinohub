package dev.pinohub.hub.installer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class UpdateRulesTest {
    private val offsave = Catalog.byId("offsave")!!

    @Test fun aNewerReleaseIsTaken() {
        assertNull(UpdateRules.refusal(offsave, "v0.3.13", "0.3.12"))
        assertNull(UpdateRules.refusal(offsave, "v0.4.0-beta.1", "0.3.12"))
        assertNull(UpdateRules.refusal(offsave, "v0.4.0", "0.4.0-beta.3"))
        // Not installed (Android did not say): the signer check still guards the install
        assertNull(UpdateRules.refusal(offsave, "v0.3.13", null))
    }

    @Test fun noDowngradeNorTheSameVersion() {
        assertEquals("not_newer", UpdateRules.refusal(offsave, "v0.3.12", "0.3.12"))
        assertEquals("not_newer", UpdateRules.refusal(offsave, "v0.3.11", "0.3.12"))
        assertEquals("not_newer", UpdateRules.refusal(offsave, "v0.4.0-beta.1", "0.4.0"))
    }

    @Test fun onlyTags() {
        assertEquals("bad_tag", UpdateRules.refusal(offsave, null, "0.3.12"))
        assertEquals("bad_tag", UpdateRules.refusal(offsave, "latest", "0.3.12"))
        assertEquals("bad_tag", UpdateRules.refusal(offsave, "v1.0.0/../../x", "0.3.12"))
        assertEquals("bad_tag", UpdateRules.refusal(offsave, "", "0.3.12"))
    }

    @Test fun notPinohubItself() {
        assertEquals("self", UpdateRules.refusal(Catalog.byId("pinohub")!!, "v9.0.0", "0.1.0"))
    }
}
