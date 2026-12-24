package app.meowwave.client

import org.junit.Assert.*
import org.junit.Test

class StorageAudioTransportTest {
    private val asset = StorageAsset("a".repeat(64), 1000, "audio/flac")

    @Test
    fun fullAndSeekRangesPreserveExactBytes() {
        assertEquals(AudioRange(0, 1000, false), AudioRange.resolve(1000, 0, -1))
        assertEquals("bytes=500-999", AudioRange.resolve(1000, 500, -1).header)
        assertEquals("bytes=950-999", AudioRange.resolve(1000, 950, 100).header)
        assertEquals(0L, AudioRange.resolve(1000, 1000, -1).length)
        assertThrows(PlaybackFailure::class.java) { AudioRange.resolve(1000, 1001, -1) }
        assertThrows(PlaybackFailure::class.java) { AudioRange.resolve(1000, -1, -1) }
    }

    @Test
    fun rejectsFullResponseForSeekAndChangedAssetOrCompressedBody() {
        val range = AudioRange.resolve(asset.size, 100, 100)
        val valid = mapOf("Content-Length" to "100", "Content-Type" to asset.mime,
            "ETag" to "\"${asset.digest}\"", "Content-Range" to "bytes 100-199/1000")
        validateAudioResponse(asset, range, 206, valid::get)
        assertThrows(PlaybackFailure::class.java) {
            validateAudioResponse(asset, range, 200, valid::get)
        }
        for ((key, value) in listOf(
            "ETag" to "\"changed\"", "Content-Length" to "99", "Content-Type" to "audio/mpeg",
            "Content-Range" to "bytes 99-198/1000", "Content-Encoding" to "gzip")) {
            assertThrows(PlaybackFailure::class.java) {
                validateAudioResponse(asset, range, 206, (valid + (key to value))::get)
            }
        }
        assertThrows(PlaybackFailure::class.java) {
            validateAudioResponse(asset, range, 302, valid::get)
        }
    }
}
