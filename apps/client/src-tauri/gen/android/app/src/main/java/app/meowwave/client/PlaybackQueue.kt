package app.meowwave.client

import android.content.Context
import android.util.AtomicFile
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.FileNotFoundException
import java.util.UUID
import kotlin.random.Random

internal const val MAX_PLAYBACK_ENTRIES = 25_000

internal data class PlaybackTrack(val recording: String, val title: String, val artist: String, val duration: Long) {
    companion object {
        fun fromRecording(track: JSONObject): PlaybackTrack {
            val artists = track.optJSONArray("artists") ?: JSONArray()
            return PlaybackTrack(canonicalUuid(track.getString("id")),
                track.getString("title").take(512),
                (0 until artists.length()).joinToString(", ") { artists.getJSONObject(it).optString("name") }.take(512),
                track.optLong("duration_ms", 0).coerceAtLeast(0))
        }
    }
}

internal val personalContextKinds=setOf("radio","mix","weekly","thematic","acoustic","discovery","forgotten")
internal data class PlaybackContext(val kind:String="queue",val source:String?=null) {
    init { require(kind in personalContextKinds || kind in setOf("track","album","artist","liked","playlist","queue"));source?.let{canonicalUuid(it)} }
    fun json()=JSONObject().put("kind",kind).apply{if(source!=null)put("id",source)}
    companion object {
        fun parse(row:JSONObject?)=if(row==null)PlaybackContext() else PlaybackContext(row.getString("kind"),row.optString("id").takeIf{it.isNotBlank()})
    }
}
internal data class PlaybackEntry(val id: String, val track: PlaybackTrack,val context:PlaybackContext=PlaybackContext()) {
    fun address(profile: PlaybackProfile) = PlaybackAddress(profile, track.recording, id)
    fun item(profile: PlaybackProfile): MediaItem = MediaItem.Builder().setMediaId(id)
        .setUri(address(profile).uri())
        .setMediaMetadata(MediaMetadata.Builder().setTitle(track.title).setArtist(track.artist).build())
        .build()
    fun json() = JSONObject().put("id", id).put("recording_id", track.recording)
        .put("title", track.title).put("artist", track.artist).put("duration_ms", track.duration).put("context",context.json())

    companion object {
        fun fromJson(json: JSONObject): PlaybackEntry = PlaybackEntry(canonicalUuid(json.getString("id")),
            PlaybackTrack(canonicalUuid(json.getString("recording_id")), json.getString("title").take(512),
                json.getString("artist").take(512), json.getLong("duration_ms").coerceAtLeast(0)),PlaybackContext.parse(json.optJSONObject("context")))
        fun create(track: PlaybackTrack,context:PlaybackContext=PlaybackContext()) = PlaybackEntry(UUID.randomUUID().toString(), track,context)
    }
}

internal fun shuffleIndices(size: Int, current: Int, seed: Long): IntArray {
    if (size == 0) return IntArray(0)
    require(current in 0 until size)
    return (listOf(current) + (0 until size).filter { it != current }.shuffled(Random(seed))).toIntArray()
}

/** Insert into the visible queue order without reshuffling the existing
 * occurrences. In shuffle mode physical indices stay stable. */
internal data class QueueInsertion(val index: Int, val order: IntArray)
internal fun queueInsertion(size: Int, current: Int, shuffled: Boolean, existing: IntArray, playNext: Boolean): QueueInsertion {
    require(size in 0 until MAX_PLAYBACK_ENTRIES)
    if(size==0)return QueueInsertion(0,intArrayOf(0))
    require(current in 0 until size)
    if(!shuffled) {
        val index=if(playNext)current+1 else size
        return QueueInsertion(index,IntArray(size+1){it})
    }
    require(existing.size==size && existing.toSet()==(0 until size).toSet())
    val visible=existing.toMutableList()
    val position=if(playNext)visible.indexOf(current)+1 else size
    visible.add(position,size)
    return QueueInsertion(size,visible.toIntArray())
}

/** Find the next playable candidate in the current visible queue order. A
 * repeat-all loop must never retry the same unavailable entries indefinitely. */
internal fun nextPersonalIndex(indices:List<Int>,current:Int,repeatAll:Boolean,unavailable:Set<Int>):Int? {
    val start=indices.indexOf(current)
    if(start<0)return null
    val candidates=indices.drop(start+1)+(if(repeatAll)indices.take(start) else emptyList())
    return candidates.firstOrNull{it !in unavailable}
}

internal data class PlaybackCheckpoint(
    val profile: PlaybackProfile,
    val queueId: String,
    val revision: Long,
    val entries: List<PlaybackEntry>,
    val index: Int,
    val position: Long,
    val shuffle: Boolean,
    val order: IntArray,
    val repeat: Int,
) {
    fun json() = JSONObject().put("version", 1).put("profile", profile.json()).put("queue_id", queueId)
        .put("revision", revision).put("entries", JSONArray(entries.map { it.json() }))
        .put("index", index).put("position_ms", position).put("shuffle", shuffle)
        .put("order", JSONArray(order.toList())).put("repeat", repeat)

    companion object {
        fun parse(json: JSONObject, profile: PlaybackProfile): PlaybackCheckpoint {
            require(json.getInt("version") == 1 && PlaybackProfile.fromJson(json.getJSONObject("profile")) == profile)
            val rows = json.getJSONArray("entries")
            require(rows.length() <= MAX_PLAYBACK_ENTRIES)
            val entries = (0 until rows.length()).map { PlaybackEntry.fromJson(rows.getJSONObject(it)) }
            require(entries.map { it.id }.toSet().size == entries.size)
            val index = json.getInt("index")
            require(if (entries.isEmpty()) index == 0 else index in entries.indices)
            val orderArray = json.getJSONArray("order")
            require(orderArray.length() == entries.size)
            val order = IntArray(entries.size) { orderArray.getInt(it) }
            require(order.toSet() == entries.indices.toSet())
            val repeat = json.getInt("repeat")
            val revision = json.getLong("revision")
            val position = json.getLong("position_ms")
            require(repeat in 0..2 && revision >= 0 && position >= 0)
            return PlaybackCheckpoint(profile, canonicalUuid(json.getString("queue_id")), revision, entries,
                index, position, json.getBoolean("shuffle"), order, repeat)
        }
    }
}

internal class PlaybackCheckpointStore(context: Context) {
    private val root = File(context.noBackupFilesDir, "profiles")

    private fun file(profile: PlaybackProfile): AtomicFile {
        val path = File(File(root, canonicalUuid(profile.server)), canonicalUuid(profile.account))
        return AtomicFile(File(path, "playback-v1.json"))
    }

    fun load(profile: PlaybackProfile): PlaybackCheckpoint? = PlaybackOwnership.whileOwned(profile) {
        try {
            val data = file(profile).openRead().use { readBounded(it, MAX_BYTES) }
            PlaybackCheckpoint.parse(JSONObject(data.toString(Charsets.UTF_8)), profile)
        } catch (_: FileNotFoundException) {
            null
        }
    }

    fun save(checkpoint: PlaybackCheckpoint) = PlaybackOwnership.whileOwned(checkpoint.profile) {
        val file = file(checkpoint.profile)
        val data = checkpoint.json().toString().toByteArray(Charsets.UTF_8)
        require(data.size <= MAX_BYTES)
        val directory = checkNotNull(file.baseFile.parentFile)
        check(directory.isDirectory || directory.mkdirs())
        val stream = file.startWrite()
        try {
            stream.write(data)
            file.finishWrite(stream)
        } catch (error: Exception) {
            file.failWrite(stream)
            throw error
        }
    }

    companion object {
        private const val MAX_BYTES = 32 * 1024 * 1024
    }
}
