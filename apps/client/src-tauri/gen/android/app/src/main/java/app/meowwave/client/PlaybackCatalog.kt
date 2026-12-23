package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject

internal object PlaybackCatalog {
    private fun track(db: SQLiteDatabase, requested: String): JSONObject? =
        ProjectionReader.recording(db, canonicalUuid(requested)).optJSONObject("recording")

    fun queue(db: SQLiteDatabase, args: JSONObject): JSObject {
        val items = JSONArray()
        fun append(recording: JSONObject?) {
            if (recording == null) return
            check(items.length() < MAX_PLAYBACK_ENTRIES)
            val track = PlaybackTrack.fromRecording(recording)
            items.put(PlaybackEntry.create(track).json())
        }
        when (args.getString("source")) {
            "single" -> append(track(db, args.getString("recording_id")))
            "catalog" -> db.rawQuery(
                "SELECT payload FROM entities WHERE kind='recording' ORDER BY entity_key", null
            ).use { rows -> while (rows.moveToNext()) append(JSONObject(rows.getString(0))) }
            "downloaded" -> {
                val seen=mutableSetOf<String>()
                db.rawQuery("SELECT recording_id FROM android_downloads WHERE state='ready' ORDER BY updated DESC",null).use { rows ->
                    while(rows.moveToNext()) {
                        val value=track(db,rows.getString(0))?:continue
                        if(seen.add(value.getString("id")))append(value)
                    }
                }
            }
            "liked" -> {
                // All effective likes, not just the visible page.
                for (id in ProjectionReader.activeLikeIds(db)) append(track(db, id))
            }
            "playlist" -> {
                val id = canonicalUuid(args.getString("playlist_id"))
                for (recording in ProjectionPlaylist.recordingIds(db, id)) append(track(db, recording))
            }
            "release" -> for(id in ProjectionBrowse.releaseTrackIds(db,canonicalUuid(args.getString("release_id")))) append(track(db,id))
            "artist" -> for(recording in ProjectionBrowse.artistTracks(db,canonicalUuid(args.getString("artist_id")))) append(recording)
            else -> error("invalid queue")
        }
        return JSObject().apply { put("entries", items) }
    }
}
