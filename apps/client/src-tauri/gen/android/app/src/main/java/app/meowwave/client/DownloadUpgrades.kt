package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONObject
import java.util.UUID

/** An upgrade never changes the ready inventory while downloading. This
 * separate durable queue shares DownloadWorker's typed ticket/block protocol. */
internal object DownloadUpgrades {
    private val activeStates=listOf("queued","downloading","retry","waiting_wifi","waiting_storage")
    private val activeSql=activeStates.joinToString(","){ "'$it'" }
    private fun now()=System.currentTimeMillis()
    private fun uuid()=UUID.randomUUID().toString()

    fun initialize(db:SQLiteDatabase){
        db.execSQL("""CREATE TABLE IF NOT EXISTS download_upgrades(
            recording_id TEXT PRIMARY KEY, baseline TEXT NOT NULL, attempt TEXT NOT NULL, state TEXT NOT NULL,
            allow_metered INTEGER NOT NULL, digest TEXT, size INTEGER NOT NULL DEFAULT 0,
            mime TEXT, duration INTEGER, bytes INTEGER NOT NULL DEFAULT 0, error TEXT,
            not_before INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL)""")
        db.execSQL("""CREATE TABLE IF NOT EXISTS flac_checks(
            recording_id TEXT PRIMARY KEY, checked INTEGER NOT NULL, attempt TEXT, target TEXT)""")
        db.execSQL("CREATE TABLE IF NOT EXISTS retired_audio(digest TEXT PRIMARY KEY)")
    }
    fun nextCheck(db:SQLiteDatabase):JSObject {
        val result=JSObject()
        db.rawQuery("""SELECT d.recording_id,d.digest FROM android_downloads d
            LEFT JOIN flac_checks c ON c.recording_id=d.recording_id
            LEFT JOIN download_upgrades u ON u.recording_id=d.recording_id
            WHERE d.state='ready' AND d.mime<>'audio/flac' AND coalesce(c.checked,0)<CAST(? AS INTEGER)
            AND (u.state IS NULL OR u.state NOT IN ($activeSql))
            ORDER BY coalesce(c.checked,0),d.recording_id LIMIT 1""",arrayOf((now()-900_000).toString())).use {
            if(it.moveToFirst()){
                result.put("recording_id",it.getString(0))
                result.put("baseline",it.getString(1))
            }
        }
        return result
    }

    fun checked(db:SQLiteDatabase,files:DownloadFiles,id:String,command:JSONObject) {
        val old=ready(db,id) ?:return
        if(old.getString("digest")!=command.getString("baseline") || active(db,id))return
        val target=command.optString("target")
        if(target.isNotEmpty() && target!=old.getString("digest") && old.getString("mime")!="audio/flac"){
            start(db,files,id,false)
        }
        db.execSQL("""INSERT OR REPLACE INTO flac_checks(recording_id,checked,attempt,target)
            VALUES(?,?,(SELECT attempt FROM download_upgrades WHERE recording_id=?),?)""",
            arrayOf<Any?>(id,now(),id,target))
    }

    private fun find(db:SQLiteDatabase,id:String):JSONObject?=
        db.rawQuery("SELECT * FROM download_upgrades WHERE recording_id=?",arrayOf(id)).use{if(it.moveToFirst())DownloadStore.rowJson(it)else null}
    private fun ready(db:SQLiteDatabase,id:String):JSONObject?=
        DownloadStore.loadRow(db,id)?.takeIf{it.getString("state")=="ready"}
    fun recoverOne(db:SQLiteDatabase,files:DownloadFiles,id:String){
        val row=find(db,id)?:return
        val old=ready(db,id)?:return
        if(row.getString("state") in activeStates && old.getString("digest")==row.getString("baseline") &&
            row.optLong("size")>0 && row.optLong("bytes")==row.optLong("size") && files.hasReady(id,row)){
            replace(db,files,old,row)
        }
    }
    fun start(db:SQLiteDatabase,files:DownloadFiles,id:String,metered:Boolean){
        val saved=ready(db,id)?:return
        if(!files.hasReady(id,saved))return
        val previous=find(db,id)
        if(previous!=null && previous.getString("state") in activeStates){
            if(metered)db.execSQL("UPDATE download_upgrades SET allow_metered=1,not_before=0 WHERE recording_id=?",arrayOf(id))
            return
        }
        db.execSQL("""INSERT OR REPLACE INTO download_upgrades(recording_id,baseline,attempt,state,allow_metered,updated)
            VALUES(?,?,?,'queued',?,?)""",arrayOf<Any?>(id,saved.getString("digest"),uuid(),if(metered)1 else 0,now()))
    }
    fun cancel(db:SQLiteDatabase,id:String){
        db.execSQL("UPDATE download_upgrades SET state='canceled',attempt=?,digest=NULL,bytes=0,size=0,error=NULL WHERE recording_id=? AND state IN ($activeSql)",
            arrayOf(uuid(),id))
    }
    fun cancelAll(db:SQLiteDatabase){
        val ids=mutableListOf<String>()
        db.rawQuery("SELECT recording_id FROM download_upgrades WHERE state IN ($activeSql)",null).use{while(it.moveToNext())ids.add(it.getString(0))}
        for(id in ids)cancel(db,id)
    }
    fun snapshot(db:SQLiteDatabase,id:String):JSONObject?=find(db,id)?.let{row->
        JSONObject().put("state",row.getString("state")).put("bytes",row.getLong("bytes"))
            .put("size",row.getLong("size")).put("error",row.opt("error")?:JSONObject.NULL)
    }
    fun count(db:SQLiteDatabase, wifiOnly:Boolean=false):Int=
        db.rawQuery("SELECT count(*) FROM download_upgrades WHERE state IN ($activeSql)"+if(wifiOnly)" AND state='waiting_wifi'" else "",null)
            .use{it.moveToFirst();it.getInt(0)}
    fun active(db:SQLiteDatabase,id:String)=find(db,id)?.getString("state") in activeStates
    fun attempts(db:SQLiteDatabase):Set<String>{
        val values=mutableSetOf<String>()
        db.rawQuery("SELECT attempt FROM download_upgrades WHERE state IN ($activeSql)",null).use{while(it.moveToNext())values.add(it.getString(0))}
        return values
    }
    fun claim(db:SQLiteDatabase,metered:Boolean,wifiOnly:Boolean):JSONObject?{
        val candidate=db.rawQuery("""SELECT u.* FROM download_upgrades u JOIN android_downloads d
            ON d.recording_id=u.recording_id AND d.state='ready' AND d.digest=u.baseline
            WHERE u.state IN ($activeSql) AND u.state<>'waiting_wifi' AND u.not_before<=?
            AND (CAST(? AS INTEGER)=0 OR u.allow_metered=1) ORDER BY u.updated LIMIT 1""",
            arrayOf(now().toString(),if(metered && wifiOnly) "1" else "0")).use{if(it.moveToFirst())DownloadStore.rowJson(it)else null}
        if(candidate!=null){
            db.execSQL("UPDATE download_upgrades SET state='downloading' WHERE recording_id=?",arrayOf(candidate.getString("recording_id")))
            candidate.put("metered_ok",!wifiOnly || candidate.getInt("allow_metered")==1)
        }
        return candidate
    }
    private fun finished(db:SQLiteDatabase,id:String,state:String,error:String?=null){
        db.execSQL("UPDATE download_upgrades SET state=?,error=?,not_before=0,updated=? WHERE recording_id=?",
            arrayOf<Any?>(state,error,now(),id))
    }
    private fun replace(db:SQLiteDatabase,files:DownloadFiles,old:JSONObject,row:JSONObject){
        val id=row.getString("recording_id")
        val imported=db.rawQuery("SELECT 1 FROM flac_checks WHERE recording_id=? AND attempt=? AND target=?",
            arrayOf(id,row.getString("attempt"),row.getString("digest"))).use{it.moveToFirst()}
        if(!files.publishUpgrade(old,row,imported)){
            files.resetPart(row.getString("attempt"))
            finished(db,id,"not_better")
            return
        }
        check(files.hasReady(id,row))
        db.execSQL("""UPDATE android_downloads SET digest=?,size=?,mime=?,duration=?,bytes=?,updated=?,
            error=NULL,unprotected_since=NULL WHERE recording_id=? AND state='ready' AND digest=?""",
            arrayOf<Any?>(row.getString("digest"),row.getLong("size"),row.getString("mime"),row.optLong("duration",0),
                row.getLong("size"),now(),id,old.getString("digest")))
        db.execSQL("INSERT OR IGNORE INTO retired_audio(digest) VALUES(?)",arrayOf(old.getString("digest")))
        finished(db,id,"complete")
    }
    fun reconcile(db:SQLiteDatabase,files:DownloadFiles,metered:Boolean,wifiOnly:Boolean){
        val retired=mutableListOf<String>()
        db.rawQuery("SELECT digest FROM retired_audio",null).use{while(it.moveToNext())retired.add(it.getString(0))}
        for(digest in retired){
            // Preserve a digest still claimed by a normal transfer or a candidate.
            val occupied=db.rawQuery("""SELECT 1 FROM android_downloads WHERE digest=? AND state<>'removed'
                UNION SELECT 1 FROM download_upgrades WHERE digest=? AND state IN ($activeSql) LIMIT 1""",arrayOf(digest,digest)).use{it.moveToFirst()}
            if(!occupied && files.discardRetired(digest))db.delete("retired_audio","digest=?",arrayOf(digest))
        }
        val active=mutableListOf<JSONObject>()
        db.rawQuery("SELECT * FROM download_upgrades WHERE state IN ($activeSql)",null).use{while(it.moveToNext())active.add(DownloadStore.rowJson(it))}
        for(row in active){
            val id=row.getString("recording_id");val saved=ready(db,id)
            if(saved==null || saved.getString("digest")!=row.getString("baseline")){cancel(db,id);continue}
            // Recovery after a crash between AtomicFile manifest publication and
            // SQLite commit. Both the previous and candidate object still exist.
            if(row.optLong("size")>0 && row.optLong("bytes")==row.optLong("size") && files.hasReady(id,row)){
                replace(db,files,saved,row)
                continue
            }
            if(metered && wifiOnly && row.getInt("allow_metered")==0)
                db.execSQL("UPDATE download_upgrades SET state='waiting_wifi' WHERE recording_id=?",arrayOf(id))
            else if(row.getString("state")=="waiting_wifi")
                db.execSQL("UPDATE download_upgrades SET state='queued',not_before=0 WHERE recording_id=?",arrayOf(id))
        }

    }
    fun work(db:SQLiteDatabase,files:DownloadFiles,id:String,attempt:String,command:JSONObject):JSObject?{
        val row=find(db,id)?:return null
        if(row.getString("attempt")!=attempt)return null
        val old=ready(db,id)
        if(row.getString("state") !in activeStates || old==null || old.getString("digest")!=row.getString("baseline"))
            return JSObject().apply{put("stale",true)}
        val action=command.getString("action")
        when(action){
            "prepare" -> {
                val digest=command.getString("digest")
                val size=command.getLong("size");val mime=command.getString("mime")
                require(digest.matches(Regex("[0-9a-f]{64}")) && size>0 && mime in setOf("audio/flac","audio/mpeg","audio/mp4","audio/aac","audio/wav","audio/ogg"))
                val target=db.rawQuery("SELECT target FROM flac_checks WHERE recording_id=? AND attempt=?",
                    arrayOf(id,attempt)).use{if(it.moveToFirst())it.getString(0) else null}
                if(digest==old.getString("digest") || (target!=null && (target!=digest || mime!="audio/flac"))){
                    files.resetPart(attempt);finished(db,id,"not_better")
                    return JSObject().apply{put("done",true)}
                }
                val changed=row.optString("digest")!=digest || row.getLong("size")!=size || row.optString("mime")!=mime
                val bytes=if(changed)0L else row.getLong("bytes")
                // Include every ready and in-flight digest once. The old ready
                // object counts until the transaction has committed.
                val used=db.rawQuery("""SELECT coalesce(sum(size),0) FROM (SELECT digest,max(size) size FROM (
                    SELECT digest,size FROM android_downloads WHERE digest IS NOT NULL AND state IN ('ready','downloading','retry','waiting_wifi','waiting_storage')
                    UNION ALL SELECT digest,size FROM download_upgrades WHERE digest IS NOT NULL AND state IN ($activeSql) AND recording_id<>?)
                    WHERE digest<>? GROUP BY digest)""",arrayOf(id,digest)).use{it.moveToFirst();it.getLong(0)}
                val quota=db.rawQuery("SELECT quota FROM download_preferences",null).use{it.moveToFirst();it.getLong(0)}
                if(size>quota || used>quota-size || files.usable()<DownloadStore.RESERVE+maxOf(0,size-bytes-minOf(size,files.readyObjectBytes(digest)))){
                    finished(db,id,"failed","DOWNLOAD_NO_SPACE");return JSObject().apply{put("error","DOWNLOAD_NO_SPACE")}
                }
                db.execSQL("UPDATE download_upgrades SET digest=?,size=?,mime=?,duration=?,bytes=?,state='downloading',error=NULL WHERE recording_id=?",
                    arrayOf<Any?>(digest,size,mime,if(command.isNull("duration"))null else command.getLong("duration"),bytes,id))
                return JSObject().apply{put("job",find(db,id))}
            }
            "progress" -> {
                val bytes=command.getLong("bytes")
                check(row.getString("state")=="downloading" && bytes in row.getLong("bytes")..row.getLong("size"))
                db.execSQL("UPDATE download_upgrades SET bytes=?,updated=? WHERE recording_id=?",arrayOf<Any?>(bytes,now(),id))
            }
            "complete" -> {check(row.getLong("size")>0 && row.getLong("bytes")==row.getLong("size"));replace(db,files,old,row)}
            "reset" -> db.execSQL("UPDATE download_upgrades SET bytes=0 WHERE recording_id=?",arrayOf(id))
            "waiting_wifi" -> finished(db,id,"waiting_wifi")
            "waiting" -> {files.resetPart(attempt);finished(db,id,"not_better")}
            "failed" -> {
                val error=command.getString("code");require(error.matches(Regex("[A-Z_]{1,64}")))
                if(command.getBoolean("retryable"))db.execSQL("UPDATE download_upgrades SET state='retry',error=?,not_before=?,updated=? WHERE recording_id=?",
                    arrayOf<Any?>(error,now()+60_000,now(),id))
                else finished(db,id,"failed",error)
            }
            else -> error("invalid upgrade work")
        }
        return JSObject()
    }
}
