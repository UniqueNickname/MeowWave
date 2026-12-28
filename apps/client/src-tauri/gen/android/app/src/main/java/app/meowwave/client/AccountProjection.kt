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
            db.execSQL("CREATE INDEX IF NOT EXISTS entities_by_playlist ON entities(kind,playlist_id)")
            db.execSQL("CREATE INDEX IF NOT EXISTS staging_by_playlist ON staging(kind,playlist_id)")
            ProjectionOutbox.initialize(db)
            PersonalCache.initialize(db)
            DownloadStore.initialize(db)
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

    private fun validateStaging(db: SQLiteDatabase) {
        check(!db.rawQuery("SELECT 1 FROM staging i LEFT JOIN staging p ON p.kind='playlist' AND p.entity_key=i.playlist_id WHERE i.kind='playlist_item' AND p.entity_key IS NULL LIMIT 1",null).use { it.moveToFirst() })
        db.rawQuery("SELECT entity_key,version,payload FROM staging WHERE kind='playlist'",null).use { playlists ->
            while (playlists.moveToNext()) {
                val id=playlists.getString(0)
                val version=playlists.getLong(1)
                val count=JSONObject(playlists.getString(2)).getInt("item_count")
                val positions=mutableSetOf<Int>()
                db.rawQuery("SELECT version,payload FROM staging WHERE kind='playlist_item' AND playlist_id=?",arrayOf(id)).use { rows ->
                    while (rows.moveToNext()) {
                        val position=JSONObject(rows.getString(1)).getInt("position")
                        check(rows.getLong(0)==version && position in 0 until count && positions.add(position))
                    }
                }
                check(positions.size==count)
            }
        }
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
            validateStaging(db)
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

    fun run(args: JSObject): JSObject {
        val directory = profile(args.getString("server"), args.getString("account"))
        val action = args.getString("action")
        if (action == "remember_artwork") {
            val owner=PlaybackProfile(args.getString("server"),args.getString("account"))
            OfflineArtwork(context,owner).remember(args.getString("id"),args.getString("artwork"))
            return JSObject()
        }
        if (action == "purge") {
            check(!directory.exists() || directory.deleteRecursively())
            return JSObject()
        }
        return database(directory).use { db ->
            transaction(db) {
                when (action) {
                    "downloads_control", "downloads_work" -> {
                        val profile=PlaybackProfile(args.getString("server"),args.getString("account"))
                        val device=canonicalUuid(args.getString("device"))
                        val files=DownloadFiles(context,profile)
                        val command=args.getJSONObject("command")
                        if(action=="downloads_control")DownloadStore.control(db,files,command)
                        else DownloadStore.work(db,files,device,command)
                    }
                    "personal_cache_read" -> PersonalCache.read(db,args.getString("key"))
                    "personal_cache_write" -> PersonalCache.write(db,args.getString("key"),args.getJSONObject("value"))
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
                    "pending" -> ProjectionOutbox.pending(db)
                    "receipts" -> { ProjectionOutbox.receipts(db, args.getJSONArray("receipts")); state(db) }
                    "enqueue_like" -> ProjectionOutbox.enqueueBoolean(db, "like", args)
                    "like_state" -> ProjectionOutbox.booleanState(db, "like", args.getString("entity_id"))
                    "enqueue_collection" -> ProjectionOutbox.enqueueBoolean(db, args.getString("kind"), args)
                    "collection_state" -> ProjectionOutbox.booleanState(db, args.getString("kind"), args.getString("entity_id"))
                    "recording" -> ProjectionReader.recording(db,args.getString("entity_id"))
                    "playback_queue" -> PlaybackCatalog.queue(db, args)
                    "playback_journal" -> {
                        val event = args.getJSONObject("event")
                        val id = canonicalUuid(event.getString("event_id"))
                        ProjectionOutbox.enqueue(db, "listening_event", id, id, 0, event)
                        JSObject()
                    }
                    "browse" -> {
                        val query = args.getJSONObject("browse")
                        if(query.getString("action")=="artwork") {
                            val profile=PlaybackProfile(args.getString("server"),args.getString("account"))
                            val id=canonicalUuid(query.getString("id"))
                            val release=ProjectionBrowse.coverRelease(db,query.getString("kind"),id)
                            val cache=OfflineArtwork(context,profile)
                            val image=cache.dataUrl(release ?: id) ?: if(query.getString("kind")=="recording") {
                                cache.embedded(id,release)
                            } else null
                            JSObject().apply{put("artwork",image ?: JSONObject.NULL)}
                        } else ProjectionBrowse.run(db,query)
                    }
                    "catalog_page" -> ProjectionReader.catalog(db,args.getString("kind"),args.getString("after",null),args.getInteger("limit",50))
                    "collection_page" -> ProjectionReader.collection(db,args.getString("kind"),args.getInteger("offset",0),args.getInteger("limit",50))
                    "playlist_read" -> ProjectionPlaylist.read(db, args)
                    "playlist_mutate" -> ProjectionPlaylist.mutate(db, args)
                    "playlist_list" -> ProjectionPlaylist.list(db, args.getInteger("offset",0), args.getInteger("limit",50))
                    "conflicts" -> ProjectionOutbox.conflicts(db)
                    "discard_conflict" -> { ProjectionOutbox.discardConflict(db,args.getString("kind"),args.getString("entity_id"));state(db) }
                    "retry_conflict" -> {
                        val kind = args.getString("kind")
                        val entity = args.getString("entity_id")
                        if (kind == "playlist_item") ProjectionPlaylist.retry(db, entity)
                        else ProjectionOutbox.retryBoolean(db, kind, entity)
                        state(db)
                    }
                    else -> error("unknown projection command")
                }
            }
        }
    }
}
