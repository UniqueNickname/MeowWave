package app.meowwave.client

import android.content.ContentValues
import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject

/** The queue is ordered by stream, not operation kind. All edits to one
 * playlist share its revision, while other streams can replay independently. */
internal object ProjectionOutbox {
    fun initialize(db: SQLiteDatabase) {
        db.execSQL("CREATE TABLE IF NOT EXISTS outbox(local_seq INTEGER PRIMARY KEY AUTOINCREMENT, op_id TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, entity_id TEXT NOT NULL, stream TEXT NOT NULL, operation TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'pending', receipt TEXT)")
        val hasStream = db.rawQuery("PRAGMA table_info(outbox)", null).use { rows ->
            var found = false
            while (rows.moveToNext()) if (rows.getString(1) == "stream") found = true
            found
        }
        if (!hasStream) {
            db.beginTransaction()
            try {
                db.execSQL("ALTER TABLE outbox ADD COLUMN stream TEXT NOT NULL DEFAULT ''")
                db.execSQL("UPDATE outbox SET stream=CASE WHEN kind LIKE 'playlist_%' THEN 'playlist:'||entity_id ELSE kind||':'||entity_id END")
                db.setTransactionSuccessful()
            } finally { db.endTransaction() }
        }
        db.execSQL("CREATE INDEX IF NOT EXISTS outbox_by_stream ON outbox(stream,local_seq,status)")
        // Retire acquisition intents left by the intermediate Android build.
        // Local download rows are untouched and continue waiting for ready Storage.
        if(db.rawQuery("SELECT 1 FROM outbox WHERE kind='storage_audio' LIMIT 1",null).use{it.moveToFirst()})
            db.delete("outbox","kind='storage_audio'",null)
    }

    fun stream(kind: String, entity: String): String =
        (if (kind.startsWith("playlist_")) "playlist" else kind) + ":" + entity

    fun conflict(db: SQLiteDatabase, stream: String): Boolean =
        db.rawQuery("SELECT 1 FROM outbox WHERE stream=? AND status='conflict' LIMIT 1", arrayOf(stream)).use { it.moveToFirst() }

    fun operations(db: SQLiteDatabase, stream: String): List<JSONObject> {
        val result = mutableListOf<JSONObject>()
        db.rawQuery("SELECT operation FROM outbox WHERE stream=? AND status IN ('pending','acked') ORDER BY local_seq", arrayOf(stream)).use { rows ->
            while (rows.moveToNext()) result.add(JSONObject(rows.getString(0)))
        }
        return result
    }

    private fun latestVersion(db: SQLiteDatabase, stream: String, base: Long): Long =
        db.rawQuery("SELECT receipt FROM outbox WHERE stream=? AND status='acked' ORDER BY local_seq DESC LIMIT 1", arrayOf(stream)).use { row ->
            if (row.moveToFirst()) maxOf(base, JSONObject(row.getString(0)).getLong("version")) else base
        }

    fun enqueue(db: SQLiteDatabase, kind: String, entity: String, opId: String, base: Long, payload: JSONObject) {
        val stream = stream(kind, entity)
        check(!conflict(db, stream))
        val operation = JSONObject().put("op_id", opId).put("kind", kind).put("entity_id", entity)
            .put("base_version", latestVersion(db, stream, base)).put("payload", payload)
        val values = ContentValues().apply {
            put("op_id", opId)
            put("kind", kind)
            put("entity_id", entity)
            put("stream", stream)
            put("operation", operation.toString())
        }
        db.insertOrThrow("outbox", null, values)
    }

    fun pending(db: SQLiteDatabase): JSObject {
        val operations = JSONArray()
        db.rawQuery("SELECT o.local_seq,o.operation FROM outbox o WHERE o.status='pending' AND NOT EXISTS(SELECT 1 FROM outbox p WHERE p.stream=o.stream AND p.local_seq<o.local_seq AND p.status IN ('pending','conflict')) ORDER BY o.local_seq LIMIT 25", null).use { rows ->
            while (rows.moveToNext()) operations.put(JSONObject(rows.getString(1)).put("local_seq", rows.getLong(0)))
        }
        return JSObject().apply { put("operations", operations) }
    }

    fun receipts(db: SQLiteDatabase, records: JSONArray) {
        for (i in 0 until records.length()) {
            val receipt = records.getJSONObject(i)
            val opId = receipt.getString("op_id")
            val kind = db.rawQuery("SELECT kind FROM outbox WHERE op_id=? AND status='pending'", arrayOf(opId)).use { row ->
                check(row.moveToFirst()); row.getString(0)
            }
            if (kind == "listening_event") {
                if (receipt.getString("status") in setOf("applied","duplicate")) {
                    check(db.delete("outbox","op_id=? AND status='pending'",arrayOf(opId)) == 1)
                } else {
                    val rejected = ContentValues().apply { put("status","rejected"); put("receipt",receipt.toString()) }
                    check(db.update("outbox",rejected,"op_id=? AND status='pending'",arrayOf(opId)) == 1)
                }
                continue
            }
            val status = when (receipt.getString("status")) {
                "conflict", "rejected", "blocked" -> if(kind=="availability") "rejected" else "conflict"
                "applied", "duplicate" -> "acked"
                else -> error("invalid receipt")
            }
            val values = ContentValues().apply {
                put("status", status)
                put("receipt", receipt.toString())
            }
            check(db.update("outbox", values, "op_id=? AND status='pending'", arrayOf(opId)) == 1)
            if (status == "acked") {
                val version = receipt.getLong("version")
                db.rawQuery("SELECT q.op_id,q.operation FROM outbox q JOIN outbox p ON p.stream=q.stream AND q.local_seq>p.local_seq WHERE p.op_id=? AND q.status='pending' ORDER BY q.local_seq LIMIT 1", arrayOf(opId)).use { row ->
                    if (row.moveToFirst()) {
                        val operation = JSONObject(row.getString(1)).put("base_version", version)
                        val updated = ContentValues().apply { put("operation", operation.toString()) }
                        check(db.update("outbox", updated, "op_id=? AND status='pending'", arrayOf(row.getString(0))) == 1)
                    }
                }
            }
        }
    }

    fun booleanState(db: SQLiteDatabase, kind: String, entity: String): JSObject {
        require(kind in setOf("like", "save_album", "follow_artist"))
        var active = false
        var version = 0L
        db.rawQuery("SELECT version,payload FROM entities WHERE kind=? AND entity_key=?", arrayOf(kind, entity)).use { row ->
            if (row.moveToFirst()) {
                version = row.getLong(0)
                active = JSONObject(row.getString(1)).getBoolean("active")
            }
        }
        val stream = stream(kind, entity)
        val conflict = conflict(db, stream)
        var pending = false
        if (!conflict) {
            operations(db, stream).lastOrNull()?.let { operation ->
                active = operation.getJSONObject("payload").getBoolean("active")
                pending = true
            }
        }
        return JSObject().apply { put("active", active); put("version", version); put("pending", pending); put("conflict", conflict) }
    }

    fun enqueueBoolean(db: SQLiteDatabase, kind: String, args: JSONObject): JSObject {
        val entity = args.getString("entity_id")
        if (kind == "like") {
            check(db.rawQuery("SELECT 1 FROM entities WHERE kind='recording' AND entity_key=?", arrayOf(entity)).use { it.moveToFirst() })
        }
        val desired = args.getBoolean("active")
        val current = booleanState(db, kind, entity)
        if (current.getBoolean("conflict") || current.getBoolean("active") == desired) return current
        enqueue(db, kind, entity, args.getString("op_id"), current.getLong("version"), JSONObject().put("active", desired))
        return booleanState(db, kind, entity)
    }

    fun conflicts(db: SQLiteDatabase): JSObject {
        val result = JSONArray()
        db.rawQuery("SELECT stream,kind,entity_id,operation,receipt FROM outbox WHERE status='conflict' ORDER BY local_seq LIMIT 100", null).use { rows ->
            while (rows.moveToNext()) {
                result.put(JSONObject().put("stream", rows.getString(0)).put("kind", rows.getString(1))
                    .put("entity_id", rows.getString(2)).put("operation", JSONObject(rows.getString(3)))
                    .put("receipt", JSONObject(rows.getString(4))))
            }
        }
        return JSObject().apply { put("items", result) }
    }

    fun unconfirmed(db: SQLiteDatabase, stream: String): List<JSONObject> {
        val result = mutableListOf<JSONObject>()
        db.rawQuery("SELECT operation FROM outbox WHERE stream=? AND status IN ('conflict','pending') ORDER BY local_seq", arrayOf(stream)).use { rows ->
            while (rows.moveToNext()) result.add(JSONObject(rows.getString(0)))
        }
        return result
    }

    fun requireFreshConflict(db: SQLiteDatabase, stream: String, currentVersion: Long) {
        check(conflict(db, stream))
        db.rawQuery("SELECT receipt FROM outbox WHERE stream=? AND status='conflict'", arrayOf(stream)).use { rows ->
            while (rows.moveToNext()) {
                val receipt = JSONObject(rows.getString(0))
                // Never rebase against a projection older than the conflict
                // receipt. A completed sync can fetch the shown server revision.
                if (receipt.has("version") && !receipt.isNull("version")) check(currentVersion >= receipt.getLong("version"))
            }
        }
    }

    fun retryBoolean(db: SQLiteDatabase, kind: String, entity: String) {
        val stream = stream(kind, entity)
        val state = booleanState(db, kind, entity)
        requireFreshConflict(db, stream, state.getLong("version"))
        val desired = unconfirmed(db, stream).last().getJSONObject("payload").getBoolean("active")
        discardConflict(db, kind, entity)
        if (desired != state.getBoolean("active")) {
            enqueue(db, kind, entity, java.util.UUID.randomUUID().toString(), state.getLong("version"), JSONObject().put("active", desired))
        }
    }

    fun discardConflict(db: SQLiteDatabase, kind: String, entity: String) {
        val stream = stream(kind, entity)
        check(conflict(db, stream))
        // Acked operations must remain until the committed server changes are pulled.
        db.delete("outbox", "stream=? AND status IN ('conflict','pending')", arrayOf(stream))
    }
}
