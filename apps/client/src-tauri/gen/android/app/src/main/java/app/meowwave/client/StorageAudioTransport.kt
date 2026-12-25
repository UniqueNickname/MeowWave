package app.meowwave.client

import org.json.JSONObject
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.net.Proxy
import java.net.URI
import javax.net.ssl.HttpsURLConnection

internal data class PlaybackProfile(val server: String, val account: String) {
    fun json() = JSONObject().put("server", server).put("account", account)
    companion object {
        fun fromJson(json: JSONObject) = PlaybackProfile(
            canonicalUuid(json.getString("server")), canonicalUuid(json.getString("account"))
        )
    }
}

internal fun canonicalUuid(value: String): String {
    require(java.util.UUID.fromString(value).toString() == value && value != "00000000-0000-0000-0000-000000000000")
    return value
}

/** Identity is pinned across reconnects and seeks, even if a different
 * Storage node serves the same object. Never resume against an upgrade.
 */
internal data class StorageAsset(val digest: String, val size: Long, val mime: String)

internal class StorageAudioGrant private constructor(
    val asset: StorageAsset,
    val url: URI,
    val ticket: String,
    val duration: Long?
) {
    companion object {
        fun parse(json: JSONObject, artwork:Boolean=false, lyrics:Boolean=false, allowCache:Boolean=false): StorageAudioGrant {
            require(!artwork || !lyrics)
            val digest = json.getString("object_key")
            require(digest.matches(Regex("[0-9a-f]{64}")))
            val size = json.getLong("size_bytes")
            require(size > 0)
            val mime = json.getString("mime_type")
            require(if(lyrics) size<=2*1024*1024 && mime=="application/json" else if(artwork) size<=8*1024*1024 && mime in setOf("image/jpeg","image/png","image/webp") else mime in setOf("audio/flac", "audio/mpeg", "audio/mp4", "audio/aac", "audio/wav", "audio/ogg"))
            val uri = URI(json.getString("url"))
            require(uri.scheme == "https" && !uri.host.isNullOrBlank() &&
                uri.rawUserInfo == null && uri.rawQuery == null && uri.rawFragment == null &&
                (uri.rawPath == "/v1/objects/${if(lyrics)"lyrics" else if(artwork)"artwork" else "audio"}/$digest" ||
                    (allowCache && !artwork && !lyrics && uri.rawPath == "/v1/objects/cache/$digest")))
            val ticket = json.getString("ticket")
            require(ticket.length <= 4096 &&
                ticket.matches(Regex("mw-storage-v1\\.[A-Za-z0-9_-]+\\.[A-Za-z0-9_-]{86}")))
            return StorageAudioGrant(StorageAsset(digest, size, mime), uri, ticket, json.optLong("duration_ms",0).takeIf { it>0 })
        }
    }
}

internal class PlaybackFailure(val code: String) : IOException(code)

internal data class AudioRange(val start: Long, val length: Long, val partial: Boolean) {
    val end: Long get() = start + length - 1
    val header: String? get() = if (partial && length > 0) "bytes=$start-$end" else null
    companion object {
        fun resolve(size: Long, start: Long, requested: Long): AudioRange {
            if (size <= 0 || start < 0 || start > size || (requested != -1L && requested <= 0)) {
                throw PlaybackFailure("AUDIO_RANGE_INVALID")
            }
            val remaining = size - start
            return AudioRange(start, if (requested == -1L) remaining else minOf(remaining, requested),
                start != 0L || requested != -1L)
        }
    }
}

/** Pure response validation. Never accept a full response for a range or
 * an unexpected digest, MIME, compressed body, or silently changed length.
 */
internal fun validateAudioResponse(
    asset: StorageAsset,
    range: AudioRange,
    status: Int,
    header: (String) -> String?
) {
    if (status == 401 || status == 403) throw PlaybackFailure("STORAGE_TICKET_REJECTED")
    if (status !in 200..299) throw PlaybackFailure("STORAGE_UNAVAILABLE")
    val expectedStatus = if (range.partial) 206 else 200
    val encoding = header("Content-Encoding")
    val expectedRange = if (range.partial) "bytes ${range.start}-${range.end}/${asset.size}" else null
    if (status != expectedStatus ||
        header("Content-Length")?.toLongOrNull() != range.length ||
        header("Content-Type") != asset.mime ||
        header("ETag") != "\"${asset.digest}\"" ||
        header("Content-Range") != expectedRange ||
        (encoding != null && !encoding.equals("identity", ignoreCase = true))
    ) {
        throw PlaybackFailure("STORAGE_AUDIO_INVALID")
    }
}

/** A read is bounded by the validated response size and errors on premature
 * EOF. Direct connection only; account tokens never enter this transport.
 */
internal class StorageAudioRead(
    private val connection: HttpsURLConnection,
    private val stream: InputStream,
    private var remaining: Long
) : PlaybackRead {
    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (remaining == 0L) return -1
        val count = stream.read(buffer, offset, minOf(remaining, length.toLong()).toInt())
        if (count < 0) throw EOFException("STORAGE_AUDIO_TRUNCATED")
        remaining -= count
        return count
    }

    override fun close() {
        try { stream.close() } finally { connection.disconnect() }
    }
}

internal object StorageAudioTransport {
    fun open(grant: StorageAudioGrant, range: AudioRange): StorageAudioRead {
        require(range.length > 0)
        val connection = grant.url.toURL().openConnection(Proxy.NO_PROXY) as HttpsURLConnection
        try {
            connection.instanceFollowRedirects = false
            connection.useCaches = false
            connection.connectTimeout = 5000
            connection.readTimeout = 20000
            connection.requestMethod = "GET"
            connection.setRequestProperty("Authorization", "Bearer ${grant.ticket}")
            connection.setRequestProperty("Accept-Encoding", "identity")
            range.header?.let { connection.setRequestProperty("Range", it) }
            val status = connection.responseCode
            validateAudioResponse(grant.asset, range, status) { name ->
                val values = connection.headerFields.entries.filter { it.key?.equals(name, true) == true }
                    .flatMap { it.value }
                if (values.size > 1) throw PlaybackFailure("STORAGE_AUDIO_INVALID")
                values.singleOrNull()
            }
            return StorageAudioRead(connection, connection.inputStream, range.length)
        } catch (error: Exception) {
            connection.disconnect()
            if (error is IOException) throw error
            throw PlaybackFailure("STORAGE_AUDIO_INVALID")
        }
    }
}
