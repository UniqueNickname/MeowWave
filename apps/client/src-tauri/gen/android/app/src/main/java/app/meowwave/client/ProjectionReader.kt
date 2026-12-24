package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject

/** Bounded native reads for subsequent player and library surfaces. */
internal object ProjectionReader {
    private fun entity(db: SQLiteDatabase, kind: String, key: String): JSONObject? =
        db.rawQuery("SELECT payload FROM entities WHERE kind=? AND entity_key=?", arrayOf(kind, key)).use { row ->
            if (row.moveToFirst()) JSONObject(row.getString(0)) else null
        }

    fun recording(db: SQLiteDatabase, requested: String): JSObject {
        val visited = mutableSetOf<String>()
        var key = requested
        repeat(16) {
            check(visited.add(key))
            val track = entity(db, "recording", key)
            if (track != null) {
                return JSObject().apply {
                    put("requested_id", requested)
                    put("canonical_id", key)
                    put("recording", track)
                }
            }
            val redirect = entity(db, "recording_redirect", key)
            if (redirect == null) {
                return JSObject().apply {
                    put("requested_id", requested)
                    put("canonical_id", key)
                    put("recording", JSONObject.NULL)
                }
            }
            key = redirect.getString("recording_id")
        }
        error("recording redirect chain too long")
    }

    fun catalog(db: SQLiteDatabase, kind: String, after: String?, limit: Int): JSObject {
        require(kind in setOf("recording", "release") && limit in 1..100)
        val items = JSONArray()
        var last: String? = null
        var more = false
        db.rawQuery("SELECT entity_key,payload FROM entities WHERE kind=? AND entity_key>? ORDER BY entity_key LIMIT ?",
            arrayOf(kind, after ?: "", (limit + 1).toString())).use { rows ->
            while (rows.moveToNext()) {
                if (items.length() == limit) { more = true; break }
                last = rows.getString(0)
                items.put(JSONObject(rows.getString(1)))
            }
        }
        return JSObject().apply {
            put("items", items)
            put("next_key", if (more) last else JSONObject.NULL)
        }
    }

    /** Personal collection overlay; stale/conflicted edits do not mask the
     * published server state. Pagination is local, not a server cursor. */
    private data class Candidate(val id: String, var active: Boolean, var changed: String, var sequence: Long = 0, var conflict: Boolean = false)

    private fun activeCollection(db: SQLiteDatabase, kind: String): List<Candidate> {
        require(kind in setOf("like", "save_album", "follow_artist"))
        val candidates = linkedMapOf<String, Candidate>()
        db.rawQuery("SELECT entity_key,payload FROM entities WHERE kind=?", arrayOf(kind)).use { rows ->
            while (rows.moveToNext()) {
                val id = rows.getString(0)
                val payload = JSONObject(rows.getString(1))
                candidates[id] = Candidate(id, payload.getBoolean("active"), payload.optString("changed_at"))
            }
        }
        // Conflicts suppress all pending overlays for that stream, irrespective
        // of how many successor edits have already been queued.
        val conflicts = mutableSetOf<String>()
        db.rawQuery("SELECT DISTINCT entity_id FROM outbox WHERE kind=? AND status='conflict'", arrayOf(kind)).use { rows ->
            while (rows.moveToNext()) conflicts.add(rows.getString(0))
        }
        db.rawQuery("SELECT entity_id,local_seq,operation FROM outbox WHERE kind=? AND status IN ('pending','acked') ORDER BY local_seq", arrayOf(kind)).use { rows ->
            while (rows.moveToNext()) {
                val id = rows.getString(0)
                if (id in conflicts) continue
                val candidate = candidates.getOrPut(id) { Candidate(id, false, "") }
                candidate.active = JSONObject(rows.getString(2)).getJSONObject("payload").getBoolean("active")
                candidate.sequence = rows.getLong(1)
            }
        }
        for (id in conflicts) candidates[id]?.conflict = true
        return candidates.values.filter { it.active }.sortedWith(
            compareByDescending<Candidate> { it.sequence }.thenByDescending { it.changed }.thenBy { it.id }
        )
    }

    fun activeLikeIds(db: SQLiteDatabase): List<String> = activeCollection(db, "like").map { it.id }
    fun activeSavedAlbumIds(db: SQLiteDatabase): List<String> = activeCollection(db, "save_album").map { it.id }

    fun collection(db: SQLiteDatabase, kind: String, offset: Int, limit: Int): JSObject {
        require(offset >= 0 && limit in 1..100)
        val active = activeCollection(db, kind)
        val end = minOf(active.size, offset.toLong().plus(limit).coerceAtMost(Int.MAX_VALUE.toLong()).toInt())
        val items = JSONArray()
        for (i in offset until end) {
            val item = active[i]
            val metadata = when(kind) {
                "like" -> recording(db,item.id).optJSONObject("recording")
                "save_album" -> ProjectionBrowse.savedAlbum(db,item.id)
                "follow_artist" -> ProjectionBrowse.followedArtist(db,item.id)
                else -> null
            }
            items.put(JSONObject().put("entity_id",item.id).put("pending",item.sequence>0)
                .put("conflict",item.conflict).put("metadata",metadata ?: JSONObject.NULL))
        }
        return JSObject().apply { put("items",items);put("next_offset",if(end<active.size)end else JSONObject.NULL) }
    }
}
