package app.meowwave.client

import android.net.Uri
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.BaseDataSource
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap

/** Internal MediaItem URI only. It cannot encode an external URL or file path. */
internal data class PlaybackAddress(val profile: PlaybackProfile, val recording: String, val entry: String) {
    fun uri(): Uri = Uri.Builder().scheme("meowwave-audio").authority("track")
        .appendPath(profile.server).appendPath(profile.account).appendPath(recording).appendPath(entry).build()

    companion object {
        fun parse(uri: Uri): PlaybackAddress {
            val parts = uri.pathSegments
            if (uri.scheme != "meowwave-audio" || uri.encodedAuthority != "track" ||
                uri.query != null || uri.fragment != null || parts.size != 4) {
                throw PlaybackFailure("STORAGE_AUDIO_INVALID")
            }
            return try {
                PlaybackAddress(PlaybackProfile(canonicalUuid(parts[0]), canonicalUuid(parts[1])),
                    canonicalUuid(parts[2]), canonicalUuid(parts[3]))
            } catch (_: Exception) {
                throw PlaybackFailure("STORAGE_AUDIO_INVALID")
            }
        }
    }
}

/** Pins the object for a single queue occurrence. Cleared when its occurrence
 * is removed or when the profile changes; incompatible replacements need a
 * deliberate new queue occurrence, not a byte-offset retry.
 */
internal class PlaybackAssetPins {
    private val pins = ConcurrentHashMap<PlaybackAddress, StorageAsset>()
    fun accepts(address: PlaybackAddress, asset: StorageAsset) = pins[address]?.let { it == asset } ?: true
    fun pin(address: PlaybackAddress, asset: StorageAsset) {
        val previous = pins.putIfAbsent(address, asset)
        if (previous != null && previous != asset) throw PlaybackFailure("STORAGE_AUDIO_CHANGED")
    }
    fun retain(addresses: Set<PlaybackAddress>) {
        pins.keys.retainAll(addresses)
    }
    fun clear() = pins.clear()
}

@UnstableApi
internal class PlaybackDataSource(
    private val account: PlaybackAccountBridge,
    private val pins: PlaybackAssetPins,
    private val local: VerifiedLocalAudio
) : BaseDataSource(true) {
    private var opened: PlaybackAddress? = null
    private var stream: PlaybackRead? = null
    private var uri: Uri? = null

    override fun open(dataSpec: DataSpec): Long {
        check(opened == null)
        transferInitializing(dataSpec)
        val address = PlaybackAddress.parse(dataSpec.uri)
        if (dataSpec.httpMethod != DataSpec.HTTP_METHOD_GET || dataSpec.httpBody != null ||
            PlaybackOwnership.current() != address.profile) throw PlaybackFailure("AUTH_SESSION_EXPIRED")
        // Use only an independently SHA-verified, app-owned ready object.
        val ready = local.find(address)
        if (ready != null && pins.accepts(address, ready.asset)) {
            val localRange = AudioRange.resolve(ready.asset.size, dataSpec.position, dataSpec.length)
            try {
                stream = local.open(ready, localRange)
                pins.pin(address, ready.asset)
                return begin(address, dataSpec, localRange.length)
            } catch (error: java.io.IOException) {
                stream?.close()
                stream = null
                if (error is PlaybackFailure && error.code == "AUTH_SESSION_EXPIRED") throw error
                if (error is PlaybackFailure && error.code == "AUDIO_LOCAL_CORRUPT") {
                    runCatching { account.request(JSONObject().put("action", "download_work")
                        .put("profile", address.profile.json()).put("command", JSONObject()
                            .put("action", "corrupt").put("recording_id", address.recording))) }
                }
                // A missing/corrupt local object is never decoded. Try Storage.
            }
        }
        // The resolver is called on Media3's loader thread for every open/seek.
        // On expiry or rejection only one fresh grant is attempted.
        var range: AudioRange? = null
        for (attempt in 0..1) {
            val grant = waitForGrant(address)
            pins.pin(address, grant.asset)
            range = AudioRange.resolve(grant.asset.size, dataSpec.position, dataSpec.length)
            if (PlaybackOwnership.current() != address.profile) throw PlaybackFailure("AUTH_SESSION_EXPIRED")
            try {
                stream = if (range.length == 0L) null else StorageAudioTransport.open(grant, range)
                break
            } catch (error: PlaybackFailure) {
                if (error.code != "STORAGE_TICKET_REJECTED" || attempt != 0) throw error
            }
        }
        return begin(address, dataSpec, checkNotNull(range).length)
    }

    private fun waitForGrant(address: PlaybackAddress): StorageAudioGrant {
        val deadline = android.os.SystemClock.elapsedRealtime() + 60_000
        while (true) {
            if (PlaybackOwnership.current() != address.profile) throw PlaybackFailure("AUTH_SESSION_EXPIRED")
            val reply = account.request(JSONObject().put("action", "playback_grant")
                .put("profile", address.profile.json()).put("recording_id", address.recording))
            reply.optString("error").takeIf { it.isNotBlank() }?.let { throw PlaybackFailure(it) }
            val value = reply.optJSONObject("value")
            if (value != null) return try {
                StorageAudioGrant.parse(value, allowCache = true)
            } catch (_: Exception) {
                throw PlaybackFailure("STORAGE_AUDIO_INVALID")
            }
            if (android.os.SystemClock.elapsedRealtime() >= deadline) throw PlaybackFailure("STORAGE_AUDIO_NOT_READY")
            try { Thread.sleep(2_000) } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                throw java.io.InterruptedIOException()
            }
        }
    }

    private fun begin(address: PlaybackAddress, dataSpec: DataSpec, length: Long): Long {
        if (PlaybackOwnership.current() != address.profile) {
            stream?.close()
            stream = null
            throw PlaybackFailure("AUTH_SESSION_EXPIRED")
        }
        opened = address
        uri = dataSpec.uri
        transferStarted(dataSpec)
        return length
    }

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        val address = checkNotNull(opened)
        if (PlaybackOwnership.current() != address.profile) throw PlaybackFailure("AUTH_SESSION_EXPIRED")
        if (length == 0) return 0
        val count = stream?.read(buffer, offset, length) ?: C.RESULT_END_OF_INPUT
        if (PlaybackOwnership.current() != address.profile) throw PlaybackFailure("AUTH_SESSION_EXPIRED")
        if (count > 0) bytesTransferred(count)
        return count
    }

    override fun getUri(): Uri? = uri

    override fun close() {
        try {
            stream?.close()
        } finally {
            stream = null
            uri = null
            if (opened != null) {
                opened = null
                transferEnded()
            }
        }
    }

    class Factory(private val account: PlaybackAccountBridge, private val pins: PlaybackAssetPins, private val local: VerifiedLocalAudio) : DataSource.Factory {
        override fun createDataSource(): DataSource = PlaybackDataSource(account, pins, local)
    }
}
