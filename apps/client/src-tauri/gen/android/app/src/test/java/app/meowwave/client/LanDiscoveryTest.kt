package app.meowwave.client

import java.net.URI
import java.net.InetAddress
import org.junit.Assert.*
import org.junit.Test

class LanDiscoveryTest {
    @Test fun onlyPairedHttpsServicesMove() {
        val host = "192.168.9.4"
        for (port in listOf(8443, 8444)) {
            assertTrue(LanDiscovery.matches(URI("https://$host:$port/a%2Fb?x=3"), host))
        }
        for (url in listOf("https://other:8443", "http://$host:8443", "https://$host:443",
            "https://user@$host:8444", "https://$host:8444/#x")) {
            assertFalse(LanDiscovery.matches(URI(url), host))
        }
    }

    @Test fun onlyFreshResponsesOnTheLocalNetworkQualify() {
        val query = "MeowWave/1 ".toByteArray() + ByteArray(16)
        val pin = ByteArray(32) { 1 }
        val local = InetAddress.getByName("10.2.3.8")
        fun valid(ip: String, data: ByteArray) = LanDiscovery.accepts(
            local, 24, InetAddress.getByName(ip), data, query, pin
        )
        assertTrue(valid("10.2.3.9", query + pin))
        assertFalse(valid("10.2.4.9", query + pin))
        assertFalse(valid("127.0.0.1", query + pin))
        assertFalse(valid("10.2.3.9", query + ByteArray(32)))
        assertFalse(valid("10.2.3.9", query.clone().also { it[14] = 1 } + pin))
        assertFalse(valid("10.2.3.9", query + pin + 1.toByte()))
    }
}
