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

    private fun artist(db: SQLiteDatabase, id: String): JSONObject? =
        db.rawQuery("""SELECT a.value FROM entities e, json_each(
            CASE WHEN e.kind='release' THEN json_extract(e.payload,'$.release.artists')
                 ELSE json_extract(e.payload,'$.artists') END) a
            WHERE e.kind IN ('recording','release') AND json_extract(a.value,'$.id')=? LIMIT 1""",
            arrayOf(id)).use { cursor -> if(cursor.moveToFirst()) JSONObject(cursor.getString(0)) else null }

    private fun placements(db: SQLiteDatabase, id: String): List<JSONObject> {
        val tracks = entity(db,"release",id)?.optJSONArray("tracks") ?: return emptyList()
        return (0 until tracks.length()).map { tracks.getJSONObject(it) }
            .sortedWith(compareBy<JSONObject> { it.optInt("disc") }.thenBy { it.optInt("position") })
    }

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
        db.rawQuery("""SELECT e.payload FROM entities e WHERE e.kind='recording'
            AND EXISTS (SELECT 1 FROM json_each(e.payload,'$.artists') a WHERE json_extract(a.value,'$.id')=?)
            ORDER BY e.entity_key""",arrayOf(id)).use { cursor ->
            buildList { while(cursor.moveToNext()) add(JSONObject(cursor.getString(0))) }
        }

    fun groupTrackIds(db: SQLiteDatabase, group: String): List<String>? =
        db.rawQuery("SELECT entity_key FROM entities WHERE kind='release' AND json_extract(payload,'$.release.group_id')=?",arrayOf(group)).use { cursor ->
            if(!cursor.moveToFirst()) null else buildList {
                do { addAll(releaseTrackIds(db,cursor.getString(0))) } while(cursor.moveToNext())
            }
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

    fun coverRelease(db: SQLiteDatabase, kind: String, id: String): String? = when(kind) {
        "release" -> id
        "recording" -> ProjectionReader.recording(db,id).optJSONObject("recording")?.optJSONObject("metadata")?.optString("release_id")?.takeIf { it.isNotBlank() }
        else -> null
    }

    fun savedAlbum(db: SQLiteDatabase, group: String): JSONObject? =
        db.rawQuery("SELECT json_extract(payload,'$.release') FROM entities WHERE kind='release' AND json_extract(payload,'$.release.group_id')=? ORDER BY entity_key LIMIT 1",
            arrayOf(group)).use { cursor -> if(cursor.moveToFirst()) JSONObject(cursor.getString(0)) else null }
    fun followedArtist(db: SQLiteDatabase, id: String): JSONObject? = artist(db,id)
}
