package dev.pinohub.hub.push

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PushProtocolTest {
    @Test
    fun normalizesTheServer() {
        assertEquals("http://server:8100", PushProtocol.normalizeServer("server:8100"))
        assertEquals("http://server.tail1.ts.net:8100", PushProtocol.normalizeServer(" http://server.tail1.ts.net:8100/ "))
        assertEquals("https://server.tail1.ts.net", PushProtocol.normalizeServer("HTTPS://server.tail1.ts.net/pinohub/"))
        assertEquals("http://100.64.0.1:8100", PushProtocol.normalizeServer("100.64.0.1:8100"))
        assertEquals("", PushProtocol.normalizeServer("  "))
        assertNull(PushProtocol.normalizeServer("ftp://server"))
        assertNull(PushProtocol.normalizeServer("http://server/disnans"))
        assertNull(PushProtocol.normalizeServer("http://"))
    }

    @Test
    fun urls() {
        assertEquals("ws://server:8100/pinohub/api/ws", PushProtocol.wsUrl("http://server:8100"))
        assertEquals("wss://s.ts.net/pinohub/api/ws", PushProtocol.wsUrl("https://s.ts.net"))
        assertEquals("http://server:8100/pinohub/api/test", PushProtocol.apiUrl("http://server:8100", "test"))
    }

    @Test
    fun readsTheServersMessages() {
        assertEquals(
            PushProtocol.Incoming.Ready("alice@github", "alice"),
            PushProtocol.parse("""{"type":"ready","login":"alice@github","name":"alice"}"""),
        )
        assertEquals(
            PushProtocol.Incoming.Ready("alice@github", "alice", up = true),
            PushProtocol.parse("""{"type":"ready","login":"alice@github","name":"alice","up":true}"""),
        )
        val m = PushProtocol.parse("""{"type":"msg","seq":12,"app":"disnans","data":{"n":1},"at":5}""")
        assertTrue(m is PushProtocol.Incoming.Msg)
        m as PushProtocol.Incoming.Msg
        assertEquals(12L, m.seq)
        assertEquals("disnans", m.app)
        assertEquals(1, m.data.getInt("n"))
        assertEquals(PushProtocol.Incoming.Error("x"), PushProtocol.parse("""{"type":"error","message":"x"}"""))
        assertEquals(PushProtocol.Incoming.Unknown, PushProtocol.parse("""{"type":"msg","app":"x"}"""))
        assertEquals(PushProtocol.Incoming.Unknown, PushProtocol.parse("nope"))
    }

    @Test
    fun writesHelloAndAck() {
        val hello = JSONObject(PushProtocol.hello("abc", "Pixel", "Android 16", mapOf("disnans" to "0.2.107")))
        assertEquals("hello", hello.getString("type"))
        assertEquals("abc", hello.getString("device"))
        assertEquals("android", hello.getString("platform"))
        assertEquals("Android 16", hello.getString("os"))
        assertEquals("0.2.107", hello.getJSONObject("apps").getString("disnans"))
        assertEquals(7L, JSONObject(PushProtocol.ack(7)).getLong("seq"))
    }

    @Test
    fun deviceIdsFitTheServersRule() {
        val id = PushProtocol.newDeviceId()
        assertEquals(32, id.length)
        assertTrue(id.all { it.isLetterOrDigit() || it == '-' || it == '_' })
    }

    @Test
    fun readsAClip() {
        val c = Clip.of(JSONObject("""{"id":"01J","from":"a@x","fromName":"a","fromDevice":null,"kind":"text","mime":"text/plain","name":"","size":3,"text":"abc"}"""))!!
        assertEquals("abc", c.text)
        assertNull(c.fromDevice)
        assertEquals("", c.fromDeviceName)
        val named = Clip.of(JSONObject("""{"id":"01K","from":"a@x","fromDevice":"d","fromDeviceName":"Pixel 9a"}"""))!!
        assertEquals("Pixel 9a", named.fromDeviceName)
        assertNull(Clip.of(JSONObject("{}")))
    }

    @Test
    fun writesAnAppsMessageForTheServer() {
        val o = JSONObject(PushProtocol.up("offsave", JSONObject().put("n", 1)))
        assertEquals("up", o.getString("type"))
        assertEquals("offsave", o.getString("app"))
        assertEquals(1, o.getJSONObject("data").getInt("n"))
    }
}
