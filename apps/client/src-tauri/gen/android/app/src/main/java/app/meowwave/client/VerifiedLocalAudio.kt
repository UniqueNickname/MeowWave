package app.meowwave.client

import android.content.Context
import org.json.JSONObject
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import java.security.MessageDigest

internal interface PlaybackRead : AutoCloseable {
    fun read(buffer: ByteArray, offset: Int, length: Int): Int
}

/** Android downloads publish immutable objects and a per-recording ready
 * descriptor only after verification. The player independently verifies
 * the opened private object before allowing bytes into the decoder.
 */
internal class VerifiedLocalAudio(context: Context) {
    private val profiles = File(context.noBackupFilesDir, "profiles")

    internal data class Ready(val asset: StorageAsset, val file: File)

    fun find(address: PlaybackAddress): Ready? {
        val scope = File(File(profiles, canonicalUuid(address.profile.server)), canonicalUuid(address.profile.account))
        val root = File(scope, "audio")
        val descriptor = File(File(root, "ready"), canonicalUuid(address.recording) + ".json")
        if (!descriptor.isFile) return null
        return try {
            val json = descriptor.inputStream().use { JSONObject(readBounded(it, 4096).toString(Charsets.UTF_8)) }
            require(json.getInt("version") == 1 && json.getString("recording_id") == address.recording)
            val digest = json.getString("object_key")
            val size = json.getLong("size_bytes")
            val mime = json.getString("mime_type")
            require(digest.matches(Regex("[0-9a-f]{64}")) && size > 0 &&
                mime in setOf("audio/flac", "audio/mp4", "audio/mpeg", "audio/wav", "audio/aac", "audio/ogg"))
            val objectFile = File(File(root, "objects"), digest)
            require(objectFile.canonicalFile == File(File(root.canonicalFile, "objects"), digest) &&
                descriptor.canonicalFile == File(File(root.canonicalFile,"ready"), descriptor.name) &&
                objectFile.isFile && objectFile.length() == size)
            Ready(StorageAsset(digest, size, mime), objectFile)
        } catch (_: Exception) { null }
    }

    /** Verification and reading use the same open descriptor, avoiding a
     * path-replacement race. Stage04 writes staging files and atomically
     * publishes immutable objects, never mutates an open object.
     */
    fun open(ready: Ready, range: AudioRange): PlaybackRead {
        val lease = AudioFileLeases.acquire(ready.file)
        val file = try { RandomAccessFile(ready.file, "r") } catch (error: Exception) { lease.close(); throw error }
        try {
            require(file.length() == ready.asset.size)
            val digest = MessageDigest.getInstance("SHA-256")
            val buffer = ByteArray(64 * 1024)
            while (true) {
                val count = file.read(buffer)
                if (count < 0) break
                digest.update(buffer, 0, count)
            }
            val hash = digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
            if (hash != ready.asset.digest || file.length() != ready.asset.size) throw PlaybackFailure("AUDIO_LOCAL_CORRUPT")
            file.seek(range.start)
            return object : PlaybackRead {
                private var remaining = range.length
                override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                    if (length == 0) return 0
                    if (remaining == 0L) return -1
                    val count = file.read(buffer, offset, minOf(remaining, length.toLong()).toInt())
                    if (count < 0) throw IOException("AUDIO_LOCAL_CORRUPT")
                    remaining -= count
                    return count
                }
                override fun close() { try { file.close() } finally { lease.close() } }
            }
        } catch (error: Exception) {
            try { file.close() } finally { lease.close() }
            if (error is IOException) throw error
            throw PlaybackFailure("AUDIO_LOCAL_CORRUPT")
        }
    }
}
