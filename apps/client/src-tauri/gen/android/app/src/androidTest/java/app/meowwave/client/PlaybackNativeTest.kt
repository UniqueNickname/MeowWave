package app.meowwave.client

import android.content.ComponentName
import android.content.Intent
import android.os.Bundle
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import androidx.media3.session.SessionResult
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.tauri.plugin.JSObject
import com.google.common.util.concurrent.ListenableFuture
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.TimeUnit

@UnstableApi
@RunWith(AndroidJUnit4::class)
class PlaybackNativeTest {
    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext
    private val profile = PlaybackFixture.profile
    private fun root(): File = File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account)

    private fun <T> main(action: () -> T): T {
        var result: Result<T>? = null
        instrumentation.runOnMainSync { result = runCatching(action) }
        return checkNotNull(result).getOrThrow()
    }

    private fun await(condition: () -> Boolean) {
        repeat(100) {
            if (condition()) return
            Thread.sleep(100)
        }
        fail("Timed out waiting for native playback")
    }

    // Generated silence is a real 44.1 kHz PCM WAV, not an external source.
    private fun wav(): ByteArray {
        val samples = 44100 * 30
        val dataBytes = samples * 2
        return ByteBuffer.allocate(44 + dataBytes).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("RIFF".toByteArray()); putInt(36 + dataBytes); put("WAVEfmt ".toByteArray())
            putInt(16); putShort(1); putShort(1); putInt(44100); putInt(88200)
            putShort(2); putShort(16); put("data".toByteArray()); putInt(dataBytes)
        }.array()
    }

    private fun local(recording: String, data: ByteArray): File {
        val digest = MessageDigest.getInstance("SHA-256").digest(data).joinToString("") { "%02x".format(it.toInt() and 0xff) }
        val dir = File(root(),"audio")
        val objects = File(dir,"objects").apply { mkdirs() }
        val ready = File(dir,"ready").apply { mkdirs() }
        val file = File(objects,digest).apply { writeBytes(data) }
        File(ready,"$recording.json").writeText(JSONObject().put("version",1).put("recording_id",recording)
            .put("object_key",digest).put("size_bytes",data.size).put("mime_type","audio/wav").toString())
        return file
    }

    private fun projection(action: String, args: JSONObject = JSONObject()): JSObject =
        AccountProjection(context).run(JSObject(args.toString()).apply { put("action",action); put("server",profile.server); put("account",profile.account) })

    private fun seedRecording(recording: String) {
        val request = UUID.randomUUID().toString()
        val snapshot = UUID.randomUUID().toString()
        projection("begin",JSONObject().put("request_id",request))
        projection("opened",JSONObject().put("request_id",request).put("snapshot_id",snapshot).put("snapshot_cursor","watermark"))
        val row = JSONObject().put("kind","recording").put("key",recording).put("version",1)
            .put("payload",JSONObject().put("id",recording).put("title","Native WAV fixture").put("duration_ms",30000)
                .put("artists",JSONArray().put(JSONObject().put("name","Fixture artist"))))
            .put("playlist_id",JSONObject.NULL)
        projection("stage",JSONObject().put("snapshot_id",snapshot).put("rows",JSONArray().put(row))
            .put("bytes",256).put("expected_count",0).put("expected_page",JSONObject.NULL).put("next_page",JSONObject.NULL))
    }

    @Test
    fun verifiedPrivateFileRejectsCorruptionAndOtherProfiles() {
        val recording = UUID.randomUUID().toString()
        val data = wav()
        try {
            val file = local(recording,data)
            val index = VerifiedLocalAudio(context)
            val address = PlaybackAddress(profile,recording,UUID.randomUUID().toString())
            val ready = checkNotNull(index.find(address))
            val range = AudioRange.resolve(ready.asset.size, 0, 20)
            index.open(ready,range).use { stream ->
                val buffer = ByteArray(20)
                assertEquals(20,stream.read(buffer,0,20))
                assertArrayEquals(data.copyOfRange(0,20),buffer)
            }
            assertNull(index.find(address.copy(profile=profile.copy(account=UUID.randomUUID().toString()))))
            file.writeBytes(data.copyOf().apply { this[100] = 1 })
            assertThrows(PlaybackFailure::class.java) { index.open(ready,range) }
        } finally { root().deleteRecursively() }
    }

    @Test
    fun queueCheckpointRestoresActualShuffleOrderAndRejectsWrongOwner() {
        PlaybackOwnership.publish(PlaybackFixture.vault)
        try {
            val playbackContext=PlaybackContext("radio",UUID.randomUUID().toString())
            val entries = (1..4).map { PlaybackEntry.create(PlaybackTrack(UUID.randomUUID().toString(),"Track $it","Artist",1000),playbackContext) }
            assertEquals(1,nextPersonalIndex(listOf(2,0,1,3),2,false,setOf(2,0)))
            assertNull(nextPersonalIndex(listOf(2,0,1,3),3,false,setOf(3)))
            assertEquals(2,nextPersonalIndex(listOf(2,0,1,3),3,true,setOf(3)))
            assertNull(nextPersonalIndex(listOf(2,0,1,3),3,true,setOf(0,1,2,3)))
            val order = shuffleIndices(entries.size,2,123)
            assertEquals(2,order.first())
            val queued=queueInsertion(4,2,true,order,true)
            assertEquals(4,queued.index)
            assertEquals(listOf(2,4)+order.drop(1),queued.order.toList())
            assertEquals(listOf(0,1,2,3,4),queueInsertion(4,1,false,intArrayOf(0,1,2,3),true).order.toList())
            assertEquals(2,queueInsertion(4,1,false,intArrayOf(0,1,2,3),true).index)
            val checkpoint = PlaybackCheckpoint(profile,UUID.randomUUID().toString(),7,entries,2,123,true,order,1)
            val storage = PlaybackCheckpointStore(context)
            storage.save(checkpoint)
            val restored = checkNotNull(storage.load(profile))
            assertEquals(entries,restored.entries)
            assertEquals("radio",restored.entries.first().context.kind)
            assertEquals(playbackContext.source,restored.entries.first().context.source)
            assertArrayEquals(order,restored.order)
            assertEquals(123L,restored.position)
            assertThrows(PlaybackFailure::class.java) { storage.load(profile.copy(account=UUID.randomUUID().toString())) }
            val eventId = UUID.randomUUID().toString()
            projection("playback_journal", JSONObject().put("event", JSONObject().put("event_id",eventId)))
            assertEquals(1,projection("pending").getJSONArray("operations").length())
            projection("receipts",JSONObject().put("receipts",JSONArray().put(JSONObject().put("op_id",eventId).put("status","applied"))))
            assertEquals(0,projection("pending").getJSONArray("operations").length())
        } finally { root().deleteRecursively(); PlaybackOwnership.publish(null) }
    }

    private fun connect(): ListenableFuture<MediaController> = main {
        MediaController.Builder(context,SessionToken(context,ComponentName(context,PlaybackService::class.java))).buildAsync()
    }

    private fun command(controller: MediaController, request: JSONObject): JSONObject {
        val result = main {
            controller.sendCustomCommand(PlaybackService.REQUEST,Bundle().apply { putString("request",request.toString()) })
        }.get(20,TimeUnit.SECONDS)
        assertEquals(result.extras.getString("error"),SessionResult.RESULT_SUCCESS,result.resultCode)
        return JSONObject(checkNotNull(result.extras.getString("response")))
    }

    @Test
    fun realMediaSessionPlaysLocalWavContinuesWithoutControllerAndRestoresPaused() {
        val vault = AccountVault(context)
        val original = vault.read() ?: JSONObject().put("version",1).put("installation",UUID.randomUUID().toString()).put("session",JSONObject.NULL).put("pairing",JSONObject.NULL).toString()
        val recording = UUID.randomUUID().toString()
        var controller: MediaController? = null
        try {
            vault.write(PlaybackFixture.vault)
            seedRecording(recording)
            local(recording,wav())
            // This hits the real Rust JNI profile gate with an Ed25519-signed
            // offline grant; no network or test bypass is added to production.
            val native = PlaybackAccountBridge(context).request(JSONObject().put("action","profile"))
            assertEquals(profile,PlaybackProfile.fromJson(native.getJSONObject("value")))
            controller = connect().get(15,TimeUnit.SECONDS)
            val first = controller
            await { command(first,JSONObject().put("kind","snapshot")).getBoolean("loaded") }
            val snapshot = command(first,JSONObject().put("kind","queue").put("source",JSONObject().put("source","single").put("recording_id",recording))
                .put("shuffle",false))
            assertEquals(recording,snapshot.getJSONObject("current").getString("recording_id"))
            await { main { first.isPlaying && first.currentPosition > 300 } }
            val before = main { first.currentPosition }
            // MediaController extrapolates position using its own event clock;
            // the custom command reports the service ExoPlayer position. Compare
            // service snapshots to each other, not two different clocks.
            val beforeInsert = command(first,JSONObject().put("kind","snapshot"))
            val beforePosition = beforeInsert.getLong("position_ms")
            assertTrue("Service must already be playing: $beforeInsert",beforePosition > 0 && beforeInsert.getBoolean("playing"))
            val entryId=snapshot.getJSONObject("current").getString("id")
            val next=command(first,JSONObject().put("kind","control").put("action","play_next").put("recording_id",recording))
            assertEquals(2,next.getInt("size"))
            assertEquals(entryId,next.getJSONObject("current").getString("id"))
            assertTrue("Insertion moved the service position backwards: $beforePosition -> ${next.getLong("position_ms")}",next.getLong("position_ms")>=beforePosition)
            assertTrue(next.getBoolean("play_when_ready"))
            val appended=command(first,JSONObject().put("kind","control").put("action","append").put("recording_id",recording))
            assertEquals(3,appended.getInt("size"))
            assertEquals(entryId,appended.getJSONObject("current").getString("id"))
            assertTrue(appended.getBoolean("play_when_ready"))
            assertTrue("Append moved the service position backwards: ${next.getLong("position_ms")} -> ${appended.getLong("position_ms")}",appended.getLong("position_ms")>=next.getLong("position_ms"))
            main { first.release() }
            controller = null
            Thread.sleep(1200)
            controller = connect().get(15,TimeUnit.SECONDS)
            val resumed = controller
            await { main { resumed.isPlaying && resumed.currentPosition > before } }
            command(resumed,JSONObject().put("kind","control").put("action","pause"))
            await { main { !resumed.isPlaying } }
            val pausedAt = main { resumed.currentPosition }
            assertTrue(pausedAt > before)
            // Ensure the native journal reached durable SQLite, even offline.
            await { runCatching { projection("pending").getJSONArray("operations").length() > 0 }.getOrDefault(false) }
            main { resumed.release(); context.stopService(Intent(context,PlaybackService::class.java)) }
            controller = null
            Thread.sleep(1000)
            controller = connect().get(15,TimeUnit.SECONDS)
            val reopened = controller
            await { command(reopened,JSONObject().put("kind","snapshot")).getBoolean("loaded") }
            val saved = command(reopened,JSONObject().put("kind","snapshot"))
            assertEquals(3,saved.getInt("size"))
            assertFalse(saved.getBoolean("playing"))
            assertFalse(saved.getBoolean("play_when_ready"))
            assertEquals(recording,saved.getJSONObject("current").getString("recording_id"))
            assertTrue(saved.getLong("position_ms") > 0)
        } finally {
            controller?.let { active -> main { active.release() } }
            main { context.stopService(Intent(context,PlaybackService::class.java)) }
            PlaybackOwnership.publish(null)
            vault.write(original)
            root().deleteRecursively()
        }
    }
}
