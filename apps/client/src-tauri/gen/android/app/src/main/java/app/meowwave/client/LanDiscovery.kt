package app.meowwave.client

import java.io.IOException
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InterfaceAddress
import java.net.NetworkInterface
import java.net.Proxy
import java.net.SocketTimeoutException
import java.net.URI
import java.net.URL
import java.security.KeyStore
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.Base64
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManagerFactory

/** The local build's existing certificate identifies both ends of a paired deployment.
 * Discovery changes only the destination socket, never the saved origin or ticket. */
internal object LanDiscovery {
    private const val PORT = 38443
    private val random = SecureRandom()
    private class Identity(val cert: X509Certificate, val host: String) {
        val pin = MessageDigest.getInstance("SHA-256").digest(cert.encoded)
        val factory = SSLContext.getInstance("TLS").apply {
            val store = KeyStore.getInstance(KeyStore.getDefaultType()).apply {
                load(null, null)
                setCertificateEntry("lan", cert)
            }
            val trust = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm())
            trust.init(store)
            init(null, trust.trustManagers, null)
        }.socketFactory
    }

    private val identity by lazy {
        if (!BuildConfig.DEBUG || BuildConfig.LAN_CERTIFICATE.isEmpty()) return@lazy null
        val input = Base64.getDecoder().decode(BuildConfig.LAN_CERTIFICATE).inputStream()
        val cert = CertificateFactory.getInstance("X.509").generateCertificate(input) as X509Certificate
        val host = cert.subjectAlternativeNames?.singleOrNull { it.first() == 7 }?.get(1) as? String
        host?.let { Identity(cert, it) }
    }

    internal fun matches(uri: URI, host: String) =
        uri.scheme == "https" && uri.host == host && uri.port in 8443..8444 &&
            uri.rawUserInfo == null && uri.rawFragment == null

    fun open(uri: URI, proxy: Proxy? = null): HttpsURLConnection {
        val paired = identity
        if (paired == null || !matches(uri, paired.host)) {
            val url = uri.toURL()
            return (if (proxy == null) url.openConnection() else url.openConnection(proxy)) as HttpsURLConnection
        }
        val address = try { discover(paired.pin) } catch (_: IOException) { null }
        val url = URL("https", address?.hostAddress ?: paired.host, uri.port, uri.toURL().file)
        val connection = url.openConnection(Proxy.NO_PROXY) as HttpsURLConnection
        connection.sslSocketFactory = paired.factory
        val platform = HttpsURLConnection.getDefaultHostnameVerifier()
        connection.hostnameVerifier = javax.net.ssl.HostnameVerifier { _, session ->
            val leaf = session.peerCertificates.firstOrNull() as? X509Certificate
            leaf == paired.cert && runCatching { leaf.checkValidity() }.isSuccess &&
                platform.verify(paired.host, session)
        }
        return connection
    }

    internal fun accepts(local: InetAddress, prefix: Int, peer: InetAddress, data: ByteArray,
                         query: ByteArray, pin: ByteArray): Boolean {
        if (local !is Inet4Address || peer !is Inet4Address || prefix !in 8..30 ||
            !local.isSiteLocalAddress || !peer.isSiteLocalAddress || !data.contentEquals(query + pin)) return false
        val a = local.address
        val b = peer.address
        return (0 until prefix).all { bit ->
            (a[bit / 8].toInt() xor b[bit / 8].toInt()) and (128 shr (bit % 8)) == 0
        }
    }

    private data class Route(val local: InterfaceAddress, val peer: InetAddress?, val expires: Long)
    private var cache: Route? = null

    @Synchronized private fun discover(pin: ByteArray): InetAddress? {
        val wifi = NetworkInterface.getNetworkInterfaces()?.asSequence()
            ?.filter { it.name.startsWith("wlan") }
            ?.flatMap { it.interfaceAddresses.asSequence() }
            ?.firstOrNull { it.broadcast != null && it.address.isSiteLocalAddress && it.networkPrefixLength.toInt() in 8..30 }
        if (wifi == null) {
            cache = null
            return null
        }
        val now = System.nanoTime()
        cache?.let { if (it.local == wifi && now < it.expires) return it.peer }
        val peer = query(wifi, pin)
        cache = Route(wifi, peer, now + if (peer == null) 2_000_000_000L else 15_000_000_000L)
        return peer
    }

    private fun query(wifi: InterfaceAddress, pin: ByteArray): InetAddress? {
        val request = "MeowWave/1 ".toByteArray() + ByteArray(16).also(random::nextBytes)
        val buffer = ByteArray(request.size + pin.size + 1)
        DatagramSocket(0, wifi.address).use { socket ->
            socket.broadcast = true
            repeat(2) {
                socket.send(DatagramPacket(request, request.size, wifi.broadcast, PORT))
                val deadline = System.nanoTime() + 300_000_000L
                while (true) {
                    val remaining = (deadline - System.nanoTime()) / 1_000_000L
                    if (remaining <= 0) break
                    socket.soTimeout = remaining.toInt()
                    val packet = DatagramPacket(buffer, buffer.size)
                    try { socket.receive(packet) } catch (_: SocketTimeoutException) { break }
                    if (packet.port == PORT && accepts(wifi.address, wifi.networkPrefixLength.toInt(),
                            packet.address, buffer.copyOf(packet.length), request, pin)) return packet.address
                }
            }
        }
        return null
    }
}
