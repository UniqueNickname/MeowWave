package app.meowwave.client

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import java.io.File
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject

/** Personal cache, independently scoped by the logical server and user UUID.
 * Staging pages never replace a visible library until the final transaction. */
internal class AccountProjection(private val context: Context) {
    private fun profile(server: String, account: String): File {
        fun id(value: String): String {
            val result = UUID.fromString(value).toString()
            require(result == value)
            return result
        }
        return File(File(File(context.noBackupFilesDir, "profiles"), id(server)), id(account))
    }

    private fun database(directory: File): SQLiteDatabase {
        check(directory.isDirectory || directory.mkdirs())
        val db = SQLiteDatabase.openOrCreateDatabase(File(directory, "library.sqlite"), null)
        try {
            db.execSQL("PRAGMA foreign_keys=ON")
            db.execSQL("CREATE TABLE IF NOT EXISTS entities(kind TEXT NOT NULL, entity_key TEXT NOT NULL, version INTEGER NOT NULL, payload TEXT NOT NULL, playlist_id TEXT, PRIMARY KEY(kind,entity_key))")
            db.execSQL("CREATE TABLE IF NOT EXISTS staging(kind TEXT NOT NULL, entity_key TEXT NOT NULL, version INTEGER NOT NULL, payload TEXT NOT NULL, playlist_id TEXT, PRIMARY KEY(kind,entity_key))")
            db.execSQL("CREATE TABLE IF NOT EXISTS checkpoint(singleton INTEGER PRIMARY KEY CHECK(singleton=1), cursor TEXT, request_id TEXT, snapshot_id TEXT, snapshot_cursor TEXT, page_cursor TEXT, staged_count INTEGER NOT NULL DEFAULT 0, staged_bytes INTEGER NOT NULL DEFAULT 0)")
            db.execSQL("INSERT OR IGNORE INTO checkpoint(singleton) VALUES(1)")
            db.execSQL("CREATE TABLE IF NOT EXISTS outbox(local_seq INTEGER PRIMARY KEY AUTOINCREMENT, op_id TEXT NOT NULL UNIQUE, kind TEXT NOT NULL, entity_id TEXT NOT NULL, operation TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'pending', receipt TEXT)")
            return db
        } catch (error: Exception) {
            db.close()
            throw error
        }
    }

    private inline fun <T> transaction(db: SQLiteDatabase, action: () -> T): T {
        db.beginTransaction()
        try {
            val result = action()
            db.setTransactionSuccessful()
            return result
        } finally {
            db.endTransaction()
        }
    }

    private fun state(db: SQLiteDatabase): JSObject {
        val result = JSObject()
        db.rawQuery("SELECT cursor,request_id,snapshot_id,snapshot_cursor,page_cursor,staged_count,staged_bytes FROM checkpoint WHERE singleton=1", null).use { row ->
            check(row.moveToFirst())
            for (i in 0..4) result.put(row.getColumnName(i), if (row.isNull(i)) JSONObject.NULL else row.getString(i))
            for (i in 5..6) result.put(row.getColumnName(i), row.getLong(i))
        }
        db.rawQuery("SELECT kind,count(*) FROM entities WHERE kind<>'like' GROUP BY kind", null).use { rows ->
            while (rows.moveToNext()) {
                result.put(rows.getString(0) + "_count", rows.getInt(1))
            }
        }
        var liked = 0
        db.rawQuery("SELECT payload FROM entities WHERE kind='like'", null).use { rows ->
            while (rows.moveToNext()) if (JSONObject(rows.getString(0)).getBoolean("active")) liked += 1
        }
        result.put("like_count", liked)
        db.rawQuery("SELECT status,count(*) FROM outbox GROUP BY status", null).use { rows ->
            while (rows.moveToNext()) {
                result.put(rows.getString(0) + "_count", rows.getInt(1))
            }
        }
        return result
    }

    private fun resetStage(db: SQLiteDatabase) {
        db.delete("staging", null, null)
        db.execSQL("UPDATE checkpoint SET request_id=NULL,snapshot_id=NULL,snapshot_cursor=NULL,page_cursor=NULL,staged_count=0,staged_bytes=0 WHERE singleton=1")
    }

    private fun rowValues(row: JSONObject): ContentValues = ContentValues().apply {
        put("kind", row.getString("kind"))
        put("entity_key", row.getString("key"))
        put("version", row.getLong("version"))
        put("payload", row.getJSONObject("payload").toString())
        if (!row.isNull("playlist_id")) put("playlist_id", row.getString("playlist_id"))
    }

    private fun stagePage(db: SQLiteDatabase, args: JSONObject) {
        val current = state(db)
        check(current.getString("snapshot_id") == args.getString("snapshot_id"))
        check(current.getString("page_cursor", null) == (if (args.isNull("expected_page")) null else args.getString("expected_page")))
        check(current.getLong("staged_count") == args.getLong("expected_count"))
        val rows = args.getJSONArray("rows")
        val count = current.getLong("staged_count") + rows.length()
        val bytes = current.getLong("staged_bytes") + args.getLong("bytes")
        require(count <= 25000 && bytes <= 16L * 1024 * 1024)
        for (i in 0 until rows.length()) {
            db.insertOrThrow("staging", null, rowValues(rows.getJSONObject(i)))
        }
        if (args.isNull("next_page")) {
            // Previous published library and cursor remain together until commit.
            db.delete("entities", null, null)
            db.execSQL("INSERT INTO entities SELECT * FROM staging")
            db.execSQL("UPDATE checkpoint SET cursor=snapshot_cursor WHERE singleton=1")
            resetStage(db)
        } else {
            db.execSQL("UPDATE checkpoint SET page_cursor=?,staged_count=?,staged_bytes=? WHERE singleton=1",
                arrayOf(args.getString("next_page"), count, bytes))
        }
    }

    private fun pullPage(db: SQLiteDatabase, args: JSONObject) {
        check(state(db).getString("cursor") == args.getString("expected_cursor"))
        val rows = args.getJSONArray("rows")
        for (i in 0 until rows.length()) {
            val row = rows.getJSONObject(i)
            val kind = row.getString("kind")
            val key = row.getString("key")
            if (kind == "playlist") {
                db.delete("entities", "kind='playlist_item' AND playlist_id=?", arrayOf(key))
            }
            if (row.isNull("payload")) {
                db.delete("entities", "kind=? AND entity_key=?", arrayOf(kind, key))
            } else {
                check(db.insertWithOnConflict("entities", null, rowValues(row), SQLiteDatabase.CONFLICT_REPLACE) >= 0)
            }
        }
        db.execSQL("UPDATE checkpoint SET cursor=? WHERE singleton=1", arrayOf(args.getString("next_cursor")))
        if (args.getBoolean("complete")) {
            // Every acknowledged operation preceded this completed pull.
            db.delete("outbox", "status='acked'", null)
        }
    }

    private fun likeState(db: SQLiteDatabase, entity: String): JSObject {
        var active = false
        var version = 0L
        db.rawQuery("SELECT version,payload FROM entities WHERE kind='like' AND entity_key=?", arrayOf(entity)).use { row ->
            if (row.moveToFirst()) {
                version = row.getLong(0)
                active = JSONObject(row.getString(1)).getBoolean("active")
            }
        }
        val conflict = db.rawQuery("SELECT 1 FROM outbox WHERE kind='like' AND entity_id=? AND status='conflict' LIMIT 1", arrayOf(entity)).use { it.moveToFirst() }
        var pending = false
        if (!conflict) {
            db.rawQuery("SELECT operation FROM outbox WHERE kind='like' AND entity_id=? AND status IN ('pending','acked') ORDER BY local_seq DESC LIMIT 1", arrayOf(entity)).use { row ->
                if (row.moveToFirst()) {
                    active = JSONObject(row.getString(0)).getJSONObject("payload").getBoolean("active")
                    pending = true
                }
            }
        }
        return JSObject().apply { put("active", active); put("version", version); put("pending", pending); put("conflict", conflict) }
    }

    private fun enqueue(db: SQLiteDatabase, args: JSONObject): JSObject {
        val entity = args.getString("entity_id")
        check(db.rawQuery("SELECT 1 FROM entities WHERE kind='recording' AND entity_key=?", arrayOf(entity)).use { it.moveToFirst() })
        val desired = args.getBoolean("active")
        val current = likeState(db, entity)
        if (current.getBoolean("conflict")) return current
        if (current.getBoolean("active") == desired) return current
        var baseVersion = current.getLong("version")
        // A receipt may be ahead of the published pull; pending successors
        // are rebased only after their predecessor receives its receipt.
        db.rawQuery("SELECT receipt FROM outbox WHERE kind='like' AND entity_id=? AND status='acked' ORDER BY local_seq DESC LIMIT 1", arrayOf(entity)).use { row ->
            if (row.moveToFirst()) baseVersion = maxOf(baseVersion, JSONObject(row.getString(0)).getLong("version"))
        }
        val opId = args.getString("op_id")
        val operation = JSONObject().put("op_id", opId).put("kind", "like").put("entity_id", entity)
            .put("base_version", baseVersion).put("payload", JSONObject().put("active", desired))
        val values = ContentValues().apply {
            put("op_id", opId)
            put("kind", "like")
            put("entity_id", entity)
            put("operation", operation.toString())
        }
        db.insertOrThrow("outbox", null, values)
        return likeState(db, entity)
    }

    private fun pending(db: SQLiteDatabase): JSObject {
        val operations = JSONArray()
        db.rawQuery("SELECT o.local_seq,o.operation FROM outbox o WHERE o.status='pending' AND NOT EXISTS(SELECT 1 FROM outbox p WHERE p.kind=o.kind AND p.entity_id=o.entity_id AND p.local_seq<o.local_seq AND p.status IN ('pending','conflict')) ORDER BY o.local_seq LIMIT 25", null).use { rows ->
            while (rows.moveToNext()) {
                operations.put(JSONObject(rows.getString(1)).put("local_seq", rows.getLong(0)))
            }
        }
        return JSObject().apply { put("operations", operations) }
    }

    private fun receipts(db: SQLiteDatabase, args: JSONObject) {
        val records = args.getJSONArray("receipts")
        for (i in 0 until records.length()) {
            val receipt = records.getJSONObject(i)
            val opId = receipt.getString("op_id")
            val status = when (receipt.getString("status")) {
                "applied", "duplicate" -> "acked"
                "conflict", "rejected", "blocked" -> "conflict"
                else -> error("invalid receipt")
            }
            val values = ContentValues().apply {
                put("status", status)
                put("receipt", receipt.toString())
            }
            check(db.update("outbox", values, "op_id=? AND status='pending'", arrayOf(opId)) == 1)
            if (status == "acked") {
                val version = receipt.getLong("version")
                db.rawQuery("SELECT q.op_id,q.operation FROM outbox q JOIN outbox p ON p.kind=q.kind AND p.entity_id=q.entity_id AND q.local_seq>p.local_seq WHERE p.op_id=? AND q.status='pending' ORDER BY q.local_seq LIMIT 1",arrayOf(opId)).use { row ->
                    if (row.moveToFirst()) {
                        val operation = JSONObject(row.getString(1)).put("base_version", version)
                        val updated = ContentValues().apply { put("operation", operation.toString()) }
                        check(db.update("outbox", updated, "op_id=? AND status='pending'", arrayOf(row.getString(0))) == 1)
                    }
                }
            }
        }
    }

    fun run(args: JSObject): JSObject {
        val directory = profile(args.getString("server"), args.getString("account"))
        val action = args.getString("action")
        if (action == "purge") {
            check(!directory.exists() || directory.deleteRecursively())
            return JSObject()
        }
        return database(directory).use { db ->
            transaction(db) {
                when (action) {
                    "state" -> state(db)
                    "begin" -> {
                        resetStage(db)
                        db.execSQL("UPDATE checkpoint SET request_id=? WHERE singleton=1", arrayOf(args.getString("request_id")))
                        state(db)
                    }
                    "opened" -> {
                        check(state(db).getString("request_id") == args.getString("request_id"))
                        db.execSQL("UPDATE checkpoint SET snapshot_id=?,snapshot_cursor=? WHERE singleton=1", arrayOf(args.getString("snapshot_id"), args.getString("snapshot_cursor")))
                        state(db)
                    }
                    "discard" -> { resetStage(db); state(db) }
                    "stage" -> { stagePage(db, args); state(db) }
                    "pull" -> { pullPage(db, args); state(db) }
                    "pending" -> pending(db)
                    "receipts" -> { receipts(db, args); state(db) }
                    "enqueue_like" -> enqueue(db, args)
                    "like_state" -> likeState(db, args.getString("entity_id"))
                    else -> error("unknown projection command")
                }
            }
        }
    }
}
