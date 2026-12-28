package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

/** Device/profile-local source preferences and immutable request receipts. The
 * phone still transfers audio exclusively from verified Storage tickets. */
internal object DownloadSources {
    private val defaults = listOf("monochrome","flacora","bandcamp","netease","hitmos_fm","soundcloud","youtube")
    fun initialize(db:SQLiteDatabase) {
        db.execSQL("""CREATE TABLE IF NOT EXISTS download_source_preferences(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), settings TEXT NOT NULL)""")
        db.execSQL("""CREATE TABLE IF NOT EXISTS download_source_requests(
            attempt TEXT PRIMARY KEY, recording_id TEXT NOT NULL, operation_id TEXT NOT NULL, preferences TEXT,
            accepted INTEGER NOT NULL DEFAULT 0, diagnostics TEXT, updated INTEGER NOT NULL)""")
    }
    private fun list(values:JSONArray):List<String> = (0 until values.length()).map{values.getString(it)}
    private fun defaultSettings()=JSONObject().put("inherit_server",true)
        .put("order",JSONArray(defaults)).put("enabled",JSONArray(defaults))
    fun settings(db:SQLiteDatabase):JSONObject =
        db.rawQuery("SELECT settings FROM download_source_preferences WHERE singleton=1",null).use{
            if(it.moveToFirst())JSONObject(it.getString(0)) else defaultSettings()
        }
    fun configure(db:SQLiteDatabase,command:JSONObject) {
        val order=list(command.getJSONArray("order"))
        val enabled=list(command.getJSONArray("enabled"))
        require(order.size==defaults.size && order.toSet()==defaults.toSet())
        require(enabled.size==enabled.toSet().size && enabled.all{it in defaults})
        val settings=JSONObject().put("inherit_server",command.getBoolean("inherit_server"))
            .put("order",JSONArray(order)).put("enabled",JSONArray(order.filter{it in enabled}))
        db.execSQL("INSERT OR REPLACE INTO download_source_preferences(singleton,settings) VALUES(1,?)",arrayOf(settings.toString()))
    }
    /** Capture once per new native attempt; edits cannot rewrite already queued work. */
    fun capture(db:SQLiteDatabase,attempt:String,recording:String) {
        val settings=settings(db)
        val preferences=if(settings.getBoolean("inherit_server"))null else settings.getJSONArray("enabled").toString()
        db.execSQL("""INSERT OR IGNORE INTO download_source_requests(attempt,recording_id,operation_id,preferences,updated)
            VALUES(?,?,?,?,?)""",arrayOf<Any?>(attempt,recording,UUID.randomUUID().toString(),preferences,System.currentTimeMillis()))
    }
    private fun receipt(db:SQLiteDatabase,attempt:String):JSONObject? =
        db.rawQuery("SELECT * FROM download_source_requests WHERE attempt=?",arrayOf(attempt)).use{
            if(!it.moveToFirst())null else DownloadStore.rowJson(it)
        }
    fun enrichJob(db:SQLiteDatabase,job:JSONObject) {
        val receipt=receipt(db,job.getString("attempt"))?:return
        job.put("acquisition_operation",receipt.getString("operation_id"))
        job.put("acquisition_recording",receipt.getString("recording_id"))
        job.put("acquisition_accepted",receipt.getInt("accepted")!=0)
        job.put("source_preferences",if(receipt.isNull("preferences"))JSONObject.NULL else JSONArray(receipt.getString("preferences")))
    }
    fun request(db:SQLiteDatabase,attempt:String):JSONObject? {
        val receipt=receipt(db,attempt)?.takeIf{it.getInt("accepted")==0}?:return null
        return JSONObject().put("recording_id",receipt.getString("recording_id")).put("operation_id",receipt.getString("operation_id"))
            .put("source_preferences",if(receipt.isNull("preferences"))JSONObject.NULL else JSONArray(receipt.getString("preferences")))
    }
    fun acknowledge(db:SQLiteDatabase,attempt:String,diagnostics:JSONObject) {
        save(db,attempt,diagnostics,true)
    }
    fun status(db:SQLiteDatabase,attempt:String,diagnostics:JSONObject) {
        save(db,attempt,diagnostics,false)
    }
    private fun save(db:SQLiteDatabase,attempt:String,diagnostics:JSONObject,accepted:Boolean) {
        // Only typed Rust replies reach this operation; never persist opaque external URLs or tokens.
        val previous=receipt(db,attempt)?:return
        val composite=if(previous.isNull("diagnostics"))JSONObject() else JSONObject(previous.getString("diagnostics"))
        composite.put(if(accepted)"submission" else "status",diagnostics)
        db.execSQL("""UPDATE download_source_requests SET accepted=max(accepted,?),diagnostics=?,updated=?
            WHERE attempt=?""",arrayOf<Any?>(if(accepted)1 else 0,composite.toString(),System.currentTimeMillis(),attempt))
    }
    fun snapshot(db:SQLiteDatabase,row:JSONObject):JSONObject? {
        val receipt=receipt(db,row.getString("attempt"))?:return null
        return JSONObject().put("accepted",receipt.getInt("accepted")!=0)
            .put("storage_ready",row.getString("state")=="ready")
            .put("requested_sources",if(receipt.isNull("preferences"))JSONObject.NULL else JSONArray(receipt.getString("preferences")))
            .put("diagnostics",if(receipt.isNull("diagnostics"))JSONObject.NULL else JSONObject(receipt.getString("diagnostics")))
            .put("updated_at",maxOf(receipt.getLong("updated"),row.getLong("updated")))
    }
    fun invalidMedia(db:SQLiteDatabase,attempt:String):Boolean {
        val row=receipt(db,attempt) ?: return false
        if(row.isNull("diagnostics"))return false
        return JSONObject(row.getString("diagnostics")).optJSONObject("status")
            ?.optJSONObject("job")?.optString("error_code")=="INVALID_MEDIA"
    }
    fun retry(db:SQLiteDatabase,attempt:String) {
        db.delete("download_source_requests","attempt=?",arrayOf(attempt))
    }
    fun prune(db:SQLiteDatabase) {
        db.execSQL("DELETE FROM download_source_requests WHERE attempt NOT IN (SELECT attempt FROM android_downloads)")
    }
}
