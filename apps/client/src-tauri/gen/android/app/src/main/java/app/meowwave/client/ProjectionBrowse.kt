package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale

/** Published local catalog projection only; never enqueues an outbox operation. */
internal object ProjectionBrowse {
    private fun rows(db: SQLiteDatabase, kind: String): List<JSONObject> = buildList {
        db.rawQuery("SELECT payload FROM entities WHERE kind=? ORDER BY entity_key", arrayOf(kind)).use { cursor ->
            while (cursor.moveToNext()) add(JSONObject(cursor.getString(0)))
        }
    }

    private fun entity(db: SQLiteDatabase, kind: String, id: String): JSONObject? =
        db.rawQuery("SELECT payload FROM entities WHERE kind=? AND entity_key=?", arrayOf(kind, id)).use { cursor ->
            if (cursor.moveToFirst()) JSONObject(cursor.getString(0)) else null
        }

    private fun artists(row: JSONObject): List<JSONObject> {
        val array = row.optJSONArray("artists") ?: return emptyList()
        return (0 until array.length()).mapNotNull { array.optJSONObject(it) }
    }

    // Android 10 system SQLite does not ship JSON1. Narrow on the canonical
    // UUID using built-in instr(), then parse and compare the actual JSON
    // field. The text predicate alone must never establish an identity.
    private fun candidates(db: SQLiteDatabase, kind: String, id: String): List<JSONObject> =
        db.rawQuery("SELECT payload FROM entities WHERE kind=? AND instr(payload,?)>0 ORDER BY entity_key",arrayOf(kind,id)).use { cursor ->
            buildList { while(cursor.moveToNext()) add(JSONObject(cursor.getString(0))) }
        }

    private fun artist(db: SQLiteDatabase, id: String): JSONObject? {
        for (row in candidates(db,"recording",id)) {
            artists(row).firstOrNull { it.optString("id")==id }?.let { return it }
        }
        for (row in candidates(db,"release",id)) {
            val release=row.optJSONObject("release") ?: continue
            artists(release).firstOrNull { it.optString("id")==id }?.let { return it }
        }
        return null
    }

    private fun placements(row: JSONObject?): List<JSONObject> {
        val tracks = row?.optJSONArray("tracks") ?: return emptyList()
        return (0 until tracks.length()).map { tracks.getJSONObject(it) }
            .sortedWith(compareBy<JSONObject> { it.optInt("disc") }.thenBy { it.optInt("position") })
    }

    private fun placements(db: SQLiteDatabase, id: String): List<JSONObject> = placements(entity(db,"release",id))

    fun releaseTrackIds(db: SQLiteDatabase, id: String): List<String> =
        placements(db,id).map { it.getString("recording_id") }

    private fun releaseTracks(db: SQLiteDatabase, id: String): List<JSONObject> =
        placements(db,id).mapNotNull { placement ->
            ProjectionReader.recording(db,placement.getString("recording_id")).optJSONObject("recording")?.apply {
                put("disc",placement.getInt("disc"))
                put("position",placement.getInt("position"))
            }
        }

    fun artistTracks(db: SQLiteDatabase, id: String): List<JSONObject> =
        candidates(db,"recording",id).filter { row -> artists(row).any { it.optString("id")==id } }

    private fun groupReleases(db: SQLiteDatabase, group: String): List<JSONObject> =
        candidates(db,"release",group).filter { it.optJSONObject("release")?.optString("group_id")==group }

    fun groupTrackIds(db: SQLiteDatabase, group: String): List<String>? =
        groupReleases(db,group).takeIf { it.isNotEmpty() }?.flatMap { row ->
            placements(row).map { it.getString("recording_id") }
        }

    private fun artistReleases(db: SQLiteDatabase, id: String): List<JSONObject> {
        val credited = artistTracks(db,id).map { it.getString("id") }.toSet()
        return rows(db,"release").mapNotNull { row ->
            val release = row.optJSONObject("release") ?: return@mapNotNull null
            val tracks = row.optJSONArray("tracks") ?: JSONArray()
            if (artists(release).any { it.optString("id") == id } ||
                (0 until tracks.length()).any { tracks.getJSONObject(it).optString("recording_id") in credited }) release else null
        }.toList()
    }

    private fun page(items: List<JSONObject>, args: JSONObject): JSObject {
        val cursor = args.optString("cursor", "")
        val offset = if (cursor.isEmpty() || cursor == "null") 0 else {
            require(cursor.startsWith("local:"))
            cursor.removePrefix("local:").toInt()
        }
        val limit = args.getInt("limit")
        require(offset in 0..25000 && limit in 1..100)
        val total = minOf(items.size,25000)
        val end = minOf(total, offset+limit)
        val array = JSONArray()
        for (index in offset until end) array.put(items[index])
        return JSObject().apply {
            put("items", array)
            put("has_more", end < total)
            put("next_cursor", if (end < total) "local:$end" else JSONObject.NULL)
        }
    }

    private fun search(db: SQLiteDatabase, args: JSONObject): JSObject {
        val query = args.getString("query").trim().lowercase(Locale.ROOT)
        require(query.isNotEmpty() && query.length <= 400)
        val result = mutableListOf<JSONObject>()
        val seen = mutableSetOf<String>()
        fun match(text: String) = text.lowercase(Locale.ROOT).contains(query)
        fun add(kind: String, row: JSONObject) {
            if (seen.add("$kind:${row.getString("id")}")) result.add(JSONObject().put("kind",kind).put(kind,row))
        }
        fun checkArtists(row: JSONObject) {
            for (artist in artists(row)) if (match(artist.optString("name"))) add("artist", artist)
        }
        for (row in rows(db,"recording")) {
            checkArtists(row)
            if (match(row.optString("title")) || artists(row).any { match(it.optString("name")) }) add("recording",row)
        }
        for (row in rows(db,"release")) {
            val release = row.optJSONObject("release") ?: continue
            checkArtists(release)
            if (match(release.optString("title")) || artists(release).any { match(it.optString("name")) }) add("release",release)
        }
        return page(result.sortedWith(compareBy<JSONObject> { when(it.getString("kind")) { "artist" -> 0; "release" -> 1; else -> 2 } }.thenBy { it.getJSONObject(it.getString("kind")).optString("title") }),args)
    }

    fun run(db: SQLiteDatabase, args: JSONObject): JSObject = when (args.getString("action")) {
        "search" -> search(db,args)
        "artist" -> JSObject(artist(db,canonicalUuid(args.getString("id")))?.toString() ?: "{}")
        "release" -> JSObject(entity(db,"release",canonicalUuid(args.getString("id")))?.optJSONObject("release")?.toString() ?: "{}")
        "artist_releases" -> page(artistReleases(db,canonicalUuid(args.getString("id"))),args)
        "artist_tracks" -> page(artistTracks(db,canonicalUuid(args.getString("id"))),args)
        "release_tracks" -> page(releaseTracks(db,canonicalUuid(args.getString("id"))),args)
        else -> error("invalid browse action")
    }

    fun recordingReleaseId(db: SQLiteDatabase, id: String): String? {
        val track = ProjectionReader.recording(db, id).optJSONObject("recording") ?: PersonalCache.recording(db, id)
        val release = track?.optJSONObject("metadata")?.optString("release_id") ?: return null
        return runCatching { canonicalUuid(release) }.getOrNull()
    }

    fun coverRelease(db: SQLiteDatabase, kind: String, id: String): String? = when(kind) {
        "release" -> id
        "recording" -> recordingReleaseId(db, id)
        else -> null
    }

    fun savedAlbum(db: SQLiteDatabase, group: String): JSONObject? =
        groupReleases(db,group).firstOrNull()?.optJSONObject("release")
    fun followedArtist(db: SQLiteDatabase, id: String): JSONObject? = artist(db,id)
}
