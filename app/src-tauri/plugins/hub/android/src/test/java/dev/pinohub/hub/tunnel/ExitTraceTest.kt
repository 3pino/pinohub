package dev.pinohub.hub.tunnel

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ExitTraceTest {
    private fun frame(cls: String, method: String) = StackTraceElement(cls, method, "X.java", 1)

    @Test
    fun namesTheThreadInsideSystemExitAndItsCaller() {
        val caller = Thread({}, "go-callback")
        val idle = Thread({}, "idle")
        val out = ExitTrace.callers(
            mapOf(
                caller to arrayOf(
                    frame("java.lang.Shutdown", "exit"),
                    frame("java.lang.Runtime", "exit"),
                    frame("java.lang.System", "exit"),
                    frame("dev.pinohub.hub.SomeClass", "stopEverything"),
                ),
                idle to arrayOf(frame("java.lang.Object", "wait")),
            ),
        )
        assertTrue(out, out.startsWith("\"go-callback\""))
        assertTrue(out, out.contains("at dev.pinohub.hub.SomeClass.stopEverything"))
        assertFalse(out, out.contains("idle"))
    }

    @Test
    fun saysSoWhenNoThreadIsInsideIt() {
        val out = ExitTrace.callers(mapOf(Thread({}, "t") to arrayOf(frame("a.B", "run"))))
        assertEquals("(no thread is inside System.exit)", out)
    }

    @Test
    fun aMethodNamedExitElsewhereIsNotTheExit() {
        val out = ExitTrace.callers(mapOf(Thread({}, "t") to arrayOf(frame("some.Menu", "exit"))))
        assertEquals("(no thread is inside System.exit)", out)
    }
}
