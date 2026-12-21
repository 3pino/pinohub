package dev.pinohub.hub.copy

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CopyRulesTest {
    @Test fun theNamesOfACopy() {
        for (label in listOf("コピー", " コピー ", "リンクをコピー", "テキストをコピー", "Copy", "copy link", "Copy to clipboard")) {
            assertTrue(label, CopyRules.isCopyLabel(label))
        }
    }

    @Test fun notACopy() {
        val long = "このメッセージには、コピーという言葉が入っていますが、ボタンではありません"
        for (label in listOf(null, "", "貼り付け", "Paste", "Copyright", "Copied", "コピーライト", long)) {
            assertFalse(label ?: "null", CopyRules.isCopyLabel(label))
        }
    }

    @Test fun theButtonIsCenteredOnTheTapAndStaysOnTheScreen() {
        assertEquals(475 to 975, CopyRules.place(500, 1000, 50, 1080, 2400))
        // At the edges
        assertEquals(0 to 0, CopyRules.place(10, 10, 50, 1080, 2400))
        assertEquals(1030 to 2350, CopyRules.place(1079, 2399, 50, 1080, 2400))
        // Nowhere said: low in the middle
        assertEquals(515 to 1775, CopyRules.place(null, null, 50, 1080, 2400))
    }

    @Test fun theAndroidAppsOfOffsavesList() {
        val json = """{"pause_apps":["android:jp.ne.paypay.android.app","windows:x.exe","android:"],"hidden":["android:a"]}"""
        assertEquals(setOf("jp.ne.paypay.android.app"), CopyRules.pausePackages(json))
        assertEquals(emptySet<String>(), CopyRules.pausePackages("{}"))
    }
}

class ServiceListTest {
    private val pkg = "dev.pinohub.app"
    private val cls = "dev.pinohub.hub.copy.CopyService"

    @Test fun takesOutOnlyItsOwn() {
        val list = "dev.offsave.app/dev.offsave.enforcer.GuardService:$pkg/$cls:com.x/.Y"
        assertEquals("dev.offsave.app/dev.offsave.enforcer.GuardService:com.x/.Y", ServiceList.without(list, pkg, cls))
        assertNull(ServiceList.without("$pkg/$cls", pkg, cls))
        assertNull(ServiceList.without(null, pkg, cls))
    }

    @Test fun putsBackOnce() {
        assertEquals("com.x/.Y:$pkg/$cls", ServiceList.with("com.x/.Y", pkg, cls))
        assertEquals("$pkg/$cls", ServiceList.with(null, pkg, cls))
        assertEquals("$pkg/$cls:com.x/.Y", ServiceList.with("$pkg/$cls:com.x/.Y", pkg, cls))
    }

    @Test fun theShortFormIsTheSame() {
        assertTrue(ServiceList.contains("dev.pinohub.hub/.copy.CopyService", "dev.pinohub.hub", cls))
        assertFalse(ServiceList.contains("com.x/.Y", pkg, cls))
    }
}

class PausePlanTest {
    private val pay = "jp.ne.paypay.android.app"
    private fun next(fg: String?, screenOn: Boolean = true, elapsedMs: Long = 1_000, unknownMs: Long = 0) =
        PausePlan.next(fg, pay, setOf(pay), setOf("com.android.systemui"), screenOn, elapsedMs, unknownMs)

    @Test fun goesOnWhileTheAppIsInFront() {
        assertEquals(PausePlan.Step.Keep(pay), next(pay))
        assertEquals(PausePlan.Step.Keep(pay), next("com.android.systemui"))
        assertEquals(PausePlan.Step.Keep(pay), next(null, unknownMs = 1_000))
    }

    @Test fun endsWhenTheAppIsLeft() {
        assertEquals(PausePlan.Step.End, next("com.android.chrome"))
        assertEquals(PausePlan.Step.End, next(pay, screenOn = false))
        assertEquals(PausePlan.Step.End, next(pay, elapsedMs = PausePlan.MAX_MS + 1))
        assertEquals(PausePlan.Step.End, next(null, unknownMs = PausePlan.UNKNOWN_GRACE_MS + 1))
    }
}
