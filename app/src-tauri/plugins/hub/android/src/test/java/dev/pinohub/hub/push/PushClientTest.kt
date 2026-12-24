package dev.pinohub.hub.push

import okhttp3.OkHttpClient
import org.junit.Assert.assertEquals
import org.junit.Test
import java.util.concurrent.TimeUnit

class PushClientTest {
    @Test fun anHttpCallDoesNotWaitForeverAsTheSocketDoes() {
        val socket = OkHttpClient.Builder().readTimeout(0, TimeUnit.MILLISECONDS).build()
        assertEquals(120_000, PushClient.apiClient(socket).readTimeoutMillis)
        assertEquals(0, socket.readTimeoutMillis)
    }
}
