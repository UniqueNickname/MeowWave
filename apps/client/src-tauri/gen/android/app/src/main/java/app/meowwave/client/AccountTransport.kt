package app.meowwave.client

import app.tauri.plugin.JSObject
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.net.URI
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLException

internal fun readBounded(input: InputStream, limit: Int): ByteArray {
    val result = ByteArrayOutputStream()
    val buffer = ByteArray(4096)
    while (true) {
        val count = input.read(buffer)
        if (count < 0) break
        require(result.size() + count <= limit)
        result.write(buffer, 0, count)
    }
    return result.toByteArray()
}

/** Called only by the native Rust account service. No generic WebView HTTP API. */
internal object AccountTransport {
    fun request(args: JSObject): JSObject {
        val uri = URI(args.getString("url"))
        require(uri.scheme == "https" && !uri.host.isNullOrBlank())
        require(uri.userInfo == null && uri.fragment == null)
        val host = uri.host.lowercase().trimEnd('.')
        require(host != "localhost" && !host.endsWith(".localhost"))
        // Rust validates all IPv4/IPv6 loopback and unspecified forms too.
        val method = args.getString("method")
        require(method in setOf("GET", "POST", "DELETE"))
        val connection = uri.toURL().openConnection() as HttpsURLConnection
        try {
            // Platform hostname verification and trust store, never a custom trust
            // manager. A redirect cannot forward a password or bearer token.
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            val artwork = CatalogArtworkTransport.accepts(method,uri)
            connection.connectTimeout = 5000
            // A cold artist page can spend ten seconds verifying provider links alone.
            connection.readTimeout = when {
                uri.path.endsWith("/v1/catalog/discovery") || uri.path.endsWith("/import-recordings") -> 60000
                artwork -> 30000
                else -> 10000
            }
            connection.requestMethod = method
            connection.setRequestProperty("Accept", if(artwork) "image/jpeg, image/png, image/webp" else "application/json")
            args.getString("bearer", null)?.let {
                require(it.matches(Regex("[A-Za-z0-9_-]{43}")))
                connection.setRequestProperty("Authorization", "Bearer $it")
            }
            args.getString("idempotency_key", null)?.let {
                require(java.util.UUID.fromString(it).toString() == it)
                connection.setRequestProperty("Idempotency-Key", it)
            }
            val limit = args.getInteger("limit", 64 * 1024)
            require(limit in 1..(2 * 1024 * 1024))
            if (method == "POST") {
                val data = args.getString("body", null)?.toByteArray(Charsets.UTF_8) ?: byteArrayOf()
                require(data.size <= if (uri.path.endsWith("/v1/sync/push")) 512 * 1024 else 64 * 1024)
                connection.setRequestProperty("Content-Type", "application/json")
                connection.doOutput = true
                connection.setFixedLengthStreamingMode(data.size)
                try {
                    connection.outputStream.use { it.write(data) }
                } finally {
                    data.fill(0)
                }
            }
            val status = connection.responseCode
            if (artwork && BuildConfig.DEBUG) android.util.Log.d("MeowWaveArtwork","Catalog HTTP $status")
            if (status in 300..399) return failure("UNEXPECTED_RESPONSE")
            if (artwork && status == 204) return JSObject().apply {
                put("status", status)
                put("body", """{"artwork":null}""")
            }
            val input = if (status >= 400) connection.errorStream else connection.inputStream
            val body = input?.use {
                if(artwork && status in 200..299) CatalogArtworkTransport.decode(it,connection.contentType ?: "")
                else readBounded(it, limit).toString(Charsets.UTF_8)
            } ?: ""
            return JSObject().apply {
                put("status", status)
                put("body", body)
                connection.getHeaderField("Retry-After")?.toLongOrNull()?.let { put("retry_after", it.coerceIn(1, 3600)) }
            }
        } catch (_: SSLException) {
            return failure("SERVER_TLS_INVALID")
        } catch (_: java.io.IOException) {
            return failure("SERVER_UNREACHABLE")
        } catch (_: IllegalArgumentException) {
            return failure("UNEXPECTED_RESPONSE")
        } catch (_: IllegalStateException) {
            return failure("UNEXPECTED_RESPONSE")
        } finally {
            connection.disconnect()
        }
    }

    fun failure(code: String): JSObject = JSObject().apply { put("error", code) }
}
