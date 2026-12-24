package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONObject

/** Profile-private bounded metadata snapshots, not the synchronized catalogue
 * or persistent audio queue. Never creates an outbox operation. */
internal object PersonalCache {
    fun initialize(db:SQLiteDatabase) {
        db.execSQL("CREATE TABLE IF NOT EXISTS personal_cache(cache_key TEXT PRIMARY KEY, payload TEXT NOT NULL, bytes INTEGER NOT NULL, updated INTEGER NOT NULL)")
    }
    fun read(db:SQLiteDatabase,key:String):JSObject {
        require(key.length in 1..13000)
        return db.rawQuery("SELECT payload FROM personal_cache WHERE cache_key=?",arrayOf(key)).use { cursor ->
            JSObject().apply { put("value",if(cursor.moveToFirst())JSONObject(cursor.getString(0)) else JSONObject.NULL) }
        }
    }
    fun recording(db:SQLiteDatabase,id:String):JSONObject? {
        return db.rawQuery("SELECT payload FROM personal_cache WHERE instr(payload,?)>0 ORDER BY updated DESC",arrayOf(id)).use { cursor ->
            while(cursor.moveToNext()) {
                val items=JSONObject(cursor.getString(0)).optJSONArray("items")?:continue
                for(i in 0 until items.length()) {
                    val row=items.optJSONObject(i)?:continue
                    val track=row.optJSONObject("recording")?:continue
                    if(row.optString("recording_id")==id && track.optString("id")==id)return@use track
                }
            }
            null
        }
    }
    fun write(db:SQLiteDatabase,key:String,value:JSONObject):JSObject {
        require(key.length in 1..13000)
        val data=value.toString()
        val size=data.toByteArray(Charsets.UTF_8).size
        require(size in 1..(2*1024*1024))
        db.execSQL("INSERT OR REPLACE INTO personal_cache(cache_key,payload,bytes,updated) VALUES(?,?,?,?)",arrayOf<Any>(key,data,size,System.currentTimeMillis()))
        // Maximum 64 snapshots and 16 MiB per account profile.
        db.execSQL("DELETE FROM personal_cache WHERE cache_key IN (SELECT cache_key FROM personal_cache ORDER BY updated DESC,cache_key LIMIT -1 OFFSET 64)")
        var total=db.rawQuery("SELECT COALESCE(SUM(bytes),0) FROM personal_cache",null).use{it.moveToFirst();it.getLong(0)}
        while(total>16L*1024*1024) {
            val oldest=db.rawQuery("SELECT cache_key,bytes FROM personal_cache ORDER BY updated,cache_key LIMIT 1",null).use{it.moveToFirst();it.getString(0) to it.getLong(1)}
            db.delete("personal_cache","cache_key=?",arrayOf(oldest.first));total-=oldest.second
        }
        return JSObject()
    }
}
