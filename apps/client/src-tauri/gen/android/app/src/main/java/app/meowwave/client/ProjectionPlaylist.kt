package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject

internal object ProjectionPlaylist {
    private data class Local(
        var card: JSONObject?,
        val items: MutableList<JSONObject>,
        val version: Long,
        val pending: Boolean,
        val conflict: Boolean
    )

    private fun itemIndex(items: List<JSONObject>, id: String): Int =
        items.indexOfFirst { it.getString("id") == id }

    private fun insertPosition(items: List<JSONObject>, payload: JSONObject, strict: Boolean): Int {
        if (payload.isNull("after_item_id")) return 0
        val index = itemIndex(items, payload.getString("after_item_id"))
        if (strict) check(index >= 0)
        return if (index >= 0) index + 1 else items.size
    }

    private fun apply(local: Local, kind: String, id: String, payload: JSONObject, strict: Boolean) {
        when (kind) {
            "playlist_create" -> {
                if (strict) check(local.card == null)
                if (local.card == null) {
                    local.card = JSONObject().put("id", id).put("title", payload.getString("title"))
                        .put("description", payload.opt("description") ?: JSONObject.NULL)
                        .put("revision", 0).put("item_count", 0)
                }
            }
            "playlist_edit" -> {
                if (strict) check(local.card != null)
                local.card?.let { card ->
                    for (field in listOf("title", "description", "cover")) {
                        if (payload.has(field)) card.put(field, payload.get(field))
                    }
                }
            }
            "playlist_delete" -> {
                if (strict) check(local.card != null)
                local.card = null
                local.items.clear()
            }
            "playlist_item" -> {
                if (strict) check(local.card != null)
                if (local.card == null) return
                val itemId = payload.getString("item_id")
                val index = itemIndex(local.items, itemId)
                when (payload.getString("action")) {
                    "insert" -> {
                        if (strict) check(index < 0)
                        if (index < 0) {
                            val item = JSONObject().put("id", itemId).put("playlist_id", id)
                                .put("recording_id", payload.getString("recording_id"))
                            local.items.add(insertPosition(local.items, payload, strict), item)
                        }
                    }
                    "move" -> {
                        if (strict) check(index >= 0 && payload.optString("after_item_id") != itemId)
                        if (index >= 0) {
                            val item = local.items.removeAt(index)
                            local.items.add(insertPosition(local.items, payload, strict), item)
                        }
                    }
                    "remove" -> {
                        if (strict) check(index >= 0)
                        if (index >= 0) local.items.removeAt(index)
                    }
                    else -> error("invalid playlist item operation")
                }
            }
            else -> error("invalid playlist operation")
        }
        local.card?.put("item_count", local.items.size)
    }

    private fun load(db: SQLiteDatabase, id: String): Local {
        var card: JSONObject? = null
        var version = 0L
        db.rawQuery("SELECT version,payload FROM entities WHERE kind='playlist' AND entity_key=?", arrayOf(id)).use { row ->
            if (row.moveToFirst()) {
                version = row.getLong(0)
                card = JSONObject(row.getString(1))
            }
        }
        val items = mutableListOf<JSONObject>()
        db.rawQuery("SELECT payload FROM entities WHERE kind='playlist_item' AND playlist_id=?", arrayOf(id)).use { rows ->
            while (rows.moveToNext()) items.add(JSONObject(rows.getString(0)))
        }
        items.sortBy { it.getLong("position") }
        val stream = ProjectionOutbox.stream("playlist_item", id)
        val conflict = ProjectionOutbox.conflict(db, stream)
        val operations = if (conflict) emptyList() else ProjectionOutbox.operations(db, stream)
        val local = Local(card, items, version, operations.isNotEmpty(), conflict)
        for (operation in operations) {
            // Apply overlays idempotently: a committed insert may be in the
            // projection before its acked outbox row is retired at pull-end.
            apply(local, operation.getString("kind"), id, operation.getJSONObject("payload"), false)
        }
        return local
    }

    private fun coverRecording(local: Local): String? {
        val members = local.items.mapTo(hashSetOf()) { it.getString("recording_id") }
        fun valid(value: String): Boolean = value in members &&
            runCatching { java.util.UUID.fromString(value).toString() == value }.getOrDefault(false)
        val explicit = local.card?.optString("cover").orEmpty()
        if (valid(explicit)) return explicit
        val fallback = local.card?.optJSONArray("cover_tracks")
        if (fallback != null) {
            for (i in 0 until fallback.length()) {
                val candidate = fallback.optString(i)
                if (valid(candidate)) return candidate
            }
        }
        return local.items.firstOrNull { valid(it.getString("recording_id")) }?.getString("recording_id")
    }

    private fun view(db: SQLiteDatabase, local: Local, id: String, offset: Int, limit: Int): JSObject {
        require(offset >= 0 && limit in 1..100)
        val list = JSONArray()
        val end = minOf(local.items.size, offset.toLong().plus(limit).coerceAtMost(Int.MAX_VALUE.toLong()).toInt())
        for (i in offset until end) {
            val item=JSONObject(local.items[i].toString()).put("position",i)
            val metadata=ProjectionReader.recording(db,item.getString("recording_id")).optJSONObject("recording")
            list.put(item.put("metadata",metadata ?: JSONObject.NULL))
        }
        return JSObject().apply {
            put("playlist_id", id)
            put("playlist", local.card?.put("cover_recording_id",coverRecording(local) ?: JSONObject.NULL) ?: JSONObject.NULL)
            put("items", list)
            put("next_offset", if (end < local.items.size) end else JSONObject.NULL)
            put("pending", local.pending)
            put("conflict", local.conflict)
        }
    }

    fun allSavedRecordingIds(db: SQLiteDatabase): List<String> {
        val ids=linkedSetOf<String>()
        db.rawQuery("SELECT entity_key FROM entities WHERE kind='playlist'",null).use { rows -> while(rows.moveToNext()) ids.add(rows.getString(0)) }
        db.rawQuery("SELECT entity_id FROM outbox WHERE kind='playlist_create' AND status IN ('pending','acked')",null).use { rows -> while(rows.moveToNext()) ids.add(rows.getString(0)) }
        return ids.flatMap { id -> val local=load(db,id); if(local.card==null)emptyList() else local.items.map { it.getString("recording_id") } }
    }

    fun recordingIds(db: SQLiteDatabase, id: String): List<String> {
        val local = load(db, id)
        check(local.card != null)
        return local.items.map { it.getString("recording_id") }
    }

    fun read(db: SQLiteDatabase, args: JSONObject): JSObject {
        val id = args.getString("entity_id")
        return view(db, load(db, id), id, args.optInt("offset", 0), args.optInt("limit", 50))
    }

    fun mutate(db: SQLiteDatabase, args: JSONObject): JSObject {
        val id = args.getString("entity_id")
        val kind = args.getString("kind")
        val payload = args.getJSONObject("payload")
        val local = load(db, id)
        if (local.conflict) return view(db, local, id, 0, 50)
        if (kind == "playlist_item" && payload.getString("action") == "insert") {
            val recording = payload.getString("recording_id")
            check(db.rawQuery("SELECT 1 FROM entities WHERE kind='recording' AND entity_key=?", arrayOf(recording)).use { it.moveToFirst() })
        }
        // Validate against the same optimistic state shown to the user.
        apply(local, kind, id, payload, true)
        ProjectionOutbox.enqueue(db, kind, id, args.getString("op_id"), local.version, payload)
        return view(db, load(db, id), id, 0, 50)
    }

    fun retry(db: SQLiteDatabase, id: String) {
        val stream = ProjectionOutbox.stream("playlist_item", id)
        val current = load(db, id)
        ProjectionOutbox.requireFreshConflict(db, stream, current.version)
        val retry = ProjectionOutbox.unconfirmed(db, stream)
        // Explicit retry of a collided create becomes a new playlist UUID,
        // never an overwrite of the existing server playlist.
        val newPlaylist = retry.firstOrNull()?.getString("kind") == "playlist_create"
        val target = if (newPlaylist) java.util.UUID.randomUUID().toString() else id
        val local = if (newPlaylist) Local(null, mutableListOf(), 0, false, false) else current
        for (operation in retry) {
            val kind = operation.getString("kind")
            val payload = operation.getJSONObject("payload")
            if (kind == "playlist_item" && payload.getString("action") == "insert") {
                val recording=payload.getString("recording_id")
                check(db.rawQuery("SELECT 1 FROM entities WHERE kind='recording' AND entity_key=?",arrayOf(recording)).use { it.moveToFirst() })
            }
            apply(local, kind, target, payload, true)
        }
        // Validate the entire sequence before replacing any old operation.
        // The enclosing SQLite transaction rolls back on any failure.
        ProjectionOutbox.discardConflict(db, "playlist_item", id)
        for (operation in retry) {
            ProjectionOutbox.enqueue(db, operation.getString("kind"), target,
                java.util.UUID.randomUUID().toString(), local.version, operation.getJSONObject("payload"))
        }
    }

    fun list(db: SQLiteDatabase, offset: Int, limit: Int): JSObject {
        require(offset >= 0 && limit in 1..100)
        val ids = linkedSetOf<String>()
        db.rawQuery("SELECT entity_key FROM entities WHERE kind='playlist' ORDER BY entity_key", null).use { rows ->
            while (rows.moveToNext()) ids.add(rows.getString(0))
        }
        db.rawQuery("SELECT entity_id FROM outbox WHERE kind='playlist_create' AND status IN ('pending','acked') ORDER BY local_seq", null).use { rows ->
            while (rows.moveToNext()) ids.add(rows.getString(0))
        }
        // Only project cards for this page; a deleted playlist is not visible.
        val cards = mutableListOf<JSONObject>()
        for (id in ids) {
            val local = load(db, id)
            local.card?.let { card ->
                cards.add(card.put("pending", local.pending).put("conflict", local.conflict).put("cover_recording_id",coverRecording(local) ?: JSONObject.NULL))
            }
        }
        cards.sortWith(compareByDescending<JSONObject> { it.optLong("revision") == 0L }.thenByDescending { it.optString("created_at") })
        val items = JSONArray()
        val end = minOf(cards.size, offset.toLong().plus(limit).coerceAtMost(Int.MAX_VALUE.toLong()).toInt())
        for (i in offset until end) items.put(cards[i])
        return JSObject().apply {
            put("items", items)
            put("next_offset", if (end < cards.size) end else JSONObject.NULL)
        }
    }
}
