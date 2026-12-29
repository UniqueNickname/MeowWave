package app.meowwave.client

import android.database.sqlite.SQLiteDatabase
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

/** Durable per-profile queue in the same transaction domain as personal
 * projections and the sync outbox. Only native typed actions reach it. */
internal object DownloadStore {
    const val DEFAULT_QUOTA = 5L * 1024 * 1024 * 1024
    const val RESERVE = 256L * 1024 * 1024
    const val RETENTION = 14L * 24 * 60 * 60 * 1000

    fun initialize(db: SQLiteDatabase) {
        db.execSQL("""CREATE TABLE IF NOT EXISTS download_preferences(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), auto_liked INTEGER NOT NULL DEFAULT 0,
            wifi_only INTEGER NOT NULL DEFAULT 1, auto_cleanup INTEGER NOT NULL DEFAULT 1,
            quota INTEGER NOT NULL DEFAULT $DEFAULT_QUOTA, generation INTEGER NOT NULL DEFAULT 0,
            last_wall INTEGER NOT NULL DEFAULT 0)""")
        db.execSQL("INSERT OR IGNORE INTO download_preferences(singleton) VALUES(1)")
        db.execSQL("""CREATE TABLE IF NOT EXISTS android_downloads(
            recording_id TEXT PRIMARY KEY, attempt TEXT NOT NULL, state TEXT NOT NULL,
            manual INTEGER NOT NULL DEFAULT 0, allow_metered INTEGER NOT NULL DEFAULT 0,
            liked INTEGER NOT NULL DEFAULT 0, digest TEXT, size INTEGER NOT NULL DEFAULT 0,
            mime TEXT, duration INTEGER, bytes INTEGER NOT NULL DEFAULT 0,
            error TEXT, not_before INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL,
            unprotected_since INTEGER, policy_generation INTEGER NOT NULL DEFAULT 0)""")
        db.execSQL("CREATE INDEX IF NOT EXISTS android_downloads_queue ON android_downloads(state,not_before,updated)")
        db.execSQL("CREATE TABLE IF NOT EXISTS download_artwork(release_id TEXT PRIMARY KEY, not_before INTEGER NOT NULL DEFAULT 0)")
        DownloadUpgrades.initialize(db)
        DownloadSources.initialize(db)
    }

    private fun prefs(db: SQLiteDatabase): JSONObject =
        db.rawQuery("SELECT auto_liked,wifi_only,auto_cleanup,quota,generation,last_wall FROM download_preferences", null).use {
            check(it.moveToFirst())
            JSONObject().put("auto_liked",it.getInt(0)!=0).put("wifi_only",it.getInt(1)!=0)
                .put("auto_cleanup",it.getInt(2)!=0).put("quota_bytes",it.getLong(3))
                .put("generation",it.getLong(4)).put("last_wall",it.getLong(5))
        }

    private fun now() = System.currentTimeMillis()
    private fun uuid() = UUID.randomUUID().toString()

    private fun canonical(db: SQLiteDatabase, requested: String): String? {
        val track = ProjectionReader.recording(db, canonicalUuid(requested))
        if (!track.isNull("recording")) return canonicalUuid(track.getString("canonical_id"))
        return PersonalCache.recording(db, requested)?.let { canonicalUuid(it.getString("id")) }
    }

    fun loadRow(db: SQLiteDatabase, id: String): JSONObject? =
        db.rawQuery("SELECT * FROM android_downloads WHERE recording_id=?",arrayOf(id)).use { cursor ->
            if (!cursor.moveToFirst()) null else rowJson(cursor)
        }

    fun rowJson(cursor: android.database.Cursor): JSONObject = JSONObject().apply {
        for (index in 0 until cursor.columnCount) {
            val name = cursor.getColumnName(index)
            put(name, when {
                cursor.isNull(index) -> JSONObject.NULL
                cursor.getType(index)==android.database.Cursor.FIELD_TYPE_INTEGER -> cursor.getLong(index)
                else -> cursor.getString(index)
            })
        }
    }

    // Android stores only local transfer jobs. New attempts capture immutable preferences for the authenticated Storage acquisition request.
    private fun enqueue(db: SQLiteDatabase, id: String, manual: Boolean, metered: Boolean, liked: Boolean, generation: Long) {
        val current = loadRow(db,id)
        if (current != null) {
            val state = current.getString("state")
            if (state == "ready" || state.startsWith("removing")) return
            if (state in setOf("canceled","removed") && !manual && current.getInt("liked")==1) return
            if (!manual && state !in setOf("canceled","paused","removed")) return
            if (manual && state in setOf("queued","downloading","waiting_storage","waiting_wifi","retry")) {
                db.execSQL("UPDATE android_downloads SET manual=1,allow_metered=max(allow_metered,?) WHERE recording_id=?",arrayOf<Any?>(if(metered)1 else 0,id))
                DownloadSources.capture(db,current.getString("attempt"),id)
                return
            }
            // Manual retry preserves a committed matching partial, while a
            // canceled job gets a new attempt and cannot be revived by old IO.
            val reset = state in setOf("canceled","removed")
            if(manual && state=="failed")DownloadSources.retry(db,current.getString("attempt"))
            db.execSQL("""UPDATE android_downloads SET state='queued',manual=max(manual,?),allow_metered=max(allow_metered,?),
                liked=max(liked,?),error=NULL,not_before=0,updated=?,attempt=CASE WHEN ?=1 THEN ? ELSE attempt END,
                bytes=CASE WHEN ?=1 THEN 0 ELSE bytes END,digest=CASE WHEN ?=1 THEN NULL ELSE digest END,
                size=CASE WHEN ?=1 THEN 0 ELSE size END,mime=CASE WHEN ?=1 THEN NULL ELSE mime END,
                duration=CASE WHEN ?=1 THEN NULL ELSE duration END,policy_generation=?
                WHERE recording_id=?""", arrayOf<Any?>(if(manual)1 else 0,if(metered)1 else 0,if(liked)1 else 0,now(),
                if(reset)1 else 0,uuid(),if(reset)1 else 0,if(reset)1 else 0,if(reset)1 else 0,if(reset)1 else 0,if(reset)1 else 0,generation,id))
        } else {
            db.execSQL("""INSERT INTO android_downloads(recording_id,attempt,state,manual,allow_metered,liked,updated,policy_generation)
                VALUES(?,?,'queued',?,?,?,?,?)""",arrayOf<Any?>(id,uuid(),if(manual)1 else 0,if(metered)1 else 0,if(liked)1 else 0,now(),generation))
        }
        // Auto-liked transfers only wait for ready Storage; they never create a global manual request.
        if(manual)loadRow(db,id)?.let{DownloadSources.capture(db,it.getString("attempt"),id)}
    }

    private fun report(db: SQLiteDatabase, device: String, id: String, state: String) {
        val stream = ProjectionOutbox.stream("availability",id)
        val pending = ProjectionOutbox.operations(db,stream).lastOrNull()
        if (pending?.getJSONObject("payload")?.optString("state") == state) return
        var version = 0L
        var serverState: String? = null
        db.rawQuery("SELECT version,payload FROM entities WHERE kind='availability' AND entity_key=?",arrayOf("$device/$id")).use {
            if(it.moveToFirst()) { version=it.getLong(0); serverState=JSONObject(it.getString(1)).getString("state") }
        }
        if (pending==null && serverState==state) return
        ProjectionOutbox.enqueue(db,"availability",id,uuid(),version,JSONObject().put("state",state))
    }

    private fun activeCanonical(db: SQLiteDatabase, values: Collection<String>): Set<String> =
        values.mapNotNull { canonical(db,it) }.toSet()

    private fun protected(db: SQLiteDatabase, likes: Set<String>): Set<String>? {
        // On any unresolved personal collection conflict or incomplete first
        // snapshot, defer the destructive retention decision.
        if (db.rawQuery("SELECT 1 FROM checkpoint WHERE cursor IS NULL OR snapshot_id IS NOT NULL",null).use { it.moveToFirst() }) return null
        if (db.rawQuery("SELECT 1 FROM outbox WHERE status='conflict' AND kind IN ('like','save_album','playlist_create','playlist_edit','playlist_delete','playlist_item') LIMIT 1",null).use { it.moveToFirst() }) return null
        val ids = likes.toMutableSet()
        ids += activeCanonical(db,ProjectionPlaylist.allSavedRecordingIds(db))
        for (album in ProjectionReader.activeSavedAlbumIds(db)) {
            val tracks = ProjectionBrowse.groupTrackIds(db,album) ?: return null
            ids += activeCanonical(db,tracks)
        }
        return ids
    }

    private fun reconcileRedirects(db:SQLiteDatabase,files:DownloadFiles) {
        val existing=mutableListOf<JSONObject>()
        db.rawQuery("SELECT * FROM android_downloads WHERE state NOT IN ('removed','removing','removing_auto')",null).use{c->while(c.moveToNext())existing.add(rowJson(c))}
        for(row in existing){
            val old=row.getString("recording_id")
            val target=canonical(db,old)?:continue
            if(target==old || loadRow(db,old)==null)continue
            DownloadUpgrades.cancel(db,old)
            val other=loadRow(db,target)
            if(other!=null && other.getString("state")=="ready")continue // preserve distinct verified copies
            if(row.getString("state")=="ready"){
                if(!files.rebind(old,target,row))continue
                if(other!=null)db.delete("android_downloads","recording_id=?",arrayOf(target))
            } else if(other!=null)continue
            db.execSQL("UPDATE android_downloads SET recording_id=? WHERE recording_id=?",arrayOf(target,old))
        }
    }

    private fun reconcile(db: SQLiteDatabase, files: DownloadFiles, device: String, metered: Boolean) {
        val settings = prefs(db)
        DownloadUpgrades.reconcile(db,files,metered,settings.getBoolean("wifi_only"))
        reconcileRedirects(db,files)
        val generation = settings.getLong("generation")
        val enabled = settings.getBoolean("auto_liked")
        val likes = activeCanonical(db, ProjectionReader.activeLikeIds(db))
        if (enabled) for (id in likes) enqueue(db,id,false,false,true,generation)
        val rows = mutableListOf<JSONObject>()
        db.rawQuery("SELECT * FROM android_downloads",null).use { c -> while(c.moveToNext()) rows.add(rowJson(c)) }
        val safe = protected(db,likes)
        val time=now()
        val previous=settings.getLong("last_wall")
        val continuous = previous>0 && time>=previous && time-previous<=24L*60*60*1000
        db.execSQL("UPDATE download_preferences SET last_wall=?",arrayOf<Any?>(time))
        for (row in rows) {
            val id=row.getString("recording_id")
            val state=row.getString("state")
            val liked=id in likes
            db.execSQL("UPDATE android_downloads SET liked=? WHERE recording_id=?",arrayOf<Any?>(if(liked)1 else 0,id))
            if (row.getInt("manual")==0 && state !in setOf("ready","canceled","removing","removing_auto","removed")) {
                if (!liked || !enabled) {
                    db.execSQL("UPDATE android_downloads SET state=?,attempt=?,bytes=0,digest=NULL,size=0,mime=NULL,duration=NULL WHERE recording_id=?",arrayOf<Any?>(if(liked)"paused" else "canceled",uuid(),id))
                    continue
                }
            }
            // A failed provider job may predate a later upload. Recheck the read ticket
            // on a subsequent worker run, keeping the accepted operation (no new POST).
            if (state=="failed" && row.optString("error")=="STORAGE_ACQUISITION_FAILED" &&
                row.getLong("not_before")<=time && DownloadSources.invalidMedia(db,row.getString("attempt"))) {
                db.execSQL("UPDATE android_downloads SET state='waiting_storage',error=NULL WHERE recording_id=?",arrayOf(id))
            }
            if (state=="ready") {
                if (!files.hasReady(id,row)) {
                    DownloadUpgrades.cancel(db,id)
                    db.execSQL("UPDATE android_downloads SET state='queued',attempt=?,bytes=0,digest=NULL,size=0,mime=NULL,duration=NULL,error='AUDIO_LOCAL_MISSING',updated=? WHERE recording_id=?",arrayOf<Any?>(uuid(),time,id))
                    report(db,device,id,"missing")
                    continue
                }
                report(db,device,id,"available")
                val release=ProjectionBrowse.recordingReleaseId(db,id)
                if(release!=null && !files.artwork.has(release))db.execSQL("INSERT OR IGNORE INTO download_artwork(release_id) VALUES(?)",arrayOf<Any?>(release))
                if (!settings.getBoolean("auto_cleanup") || safe==null || canonical(db,id)==null || canonical(db,id) in safe || DownloadUpgrades.active(db,id) || !continuous) {
                    db.execSQL("UPDATE android_downloads SET unprotected_since=NULL WHERE recording_id=?",arrayOf<Any?>(id))
                } else {
                    val since=if(row.isNull("unprotected_since"))time else row.getLong("unprotected_since")
                    if (time>=since && time-since>=RETENTION) {
                        db.execSQL("UPDATE android_downloads SET state='removing_auto',updated=? WHERE recording_id=?",arrayOf<Any?>(time,id))
                    } else db.execSQL("UPDATE android_downloads SET unprotected_since=? WHERE recording_id=?",arrayOf<Any?>(since,id))
                }
            } else if (state=="removed") {
                report(db,device,id,"removed")
            } else if (state=="removing_auto" && (safe==null || canonical(db,id)==null || canonical(db,id) in safe || !settings.getBoolean("auto_cleanup"))) {
                db.execSQL("UPDATE android_downloads SET state='ready',unprotected_since=NULL WHERE recording_id=?",arrayOf<Any?>(id))
            } else if (state in setOf("queued","downloading","waiting_wifi","retry","waiting_storage")) {
                if (metered && settings.getBoolean("wifi_only") && row.getInt("allow_metered")==0) {
                    db.execSQL("UPDATE android_downloads SET state='waiting_wifi' WHERE recording_id=?",arrayOf<Any?>(id))
                } else if (state=="waiting_wifi") {
                    db.execSQL("UPDATE android_downloads SET state='queued',not_before=0 WHERE recording_id=?",arrayOf<Any?>(id))
                }
            }
        }
        files.cleanParts(rows.mapNotNull { if(it.getString("state") in setOf("canceled","paused","ready","removed"))null else it.getString("attempt") }.toSet()+DownloadUpgrades.attempts(db))
    }

    private const val cancelable = "'queued','downloading','waiting_storage','waiting_wifi','retry','failed','paused'"

    private fun cancelAll(db: SQLiteDatabase) {
        val ids = mutableListOf<String>()
        db.rawQuery("SELECT recording_id FROM android_downloads WHERE state IN ($cancelable)", null).use { c ->
            while (c.moveToNext()) ids.add(c.getString(0))
        }
        // Rotate every attempt to fence any Worker still writing to the old one.
        for (id in ids) db.execSQL("UPDATE android_downloads SET state='canceled',attempt=?,bytes=0,digest=NULL,size=0,error=NULL,updated=? WHERE recording_id=?",arrayOf<Any?>(uuid(),now(),id))
        DownloadUpgrades.cancelAll(db)
    }

    private fun snapshot(db: SQLiteDatabase,files:DownloadFiles,offset: Int=0,limit:Int=30): JSObject {
        require(offset in 0..25000 && limit in 1..100)
        val items=JSONArray()
        db.rawQuery("SELECT * FROM android_downloads WHERE state<>'removed' ORDER BY updated DESC, recording_id LIMIT ? OFFSET ?",arrayOf(limit.toString(),offset.toString())).use { c ->
            while(c.moveToNext()) {
                val row=rowJson(c)
                val recordingId = row.getString("recording_id")
                val track = ProjectionReader.recording(db,recordingId).optJSONObject("recording") ?: PersonalCache.recording(db,recordingId)
                row.put("title",track?.optString("title") ?: "")
                val artists=track?.optJSONArray("artists") ?: JSONArray()
                val release = ProjectionBrowse.recordingReleaseId(db, recordingId)
                row.put("release_id", release ?: JSONObject.NULL)
                row.put("cover", files.artwork.dataUrl(release ?: recordingId) ?: JSONObject.NULL)
                row.put("upgrade",DownloadUpgrades.snapshot(db,row.getString("recording_id"))?:JSONObject.NULL)
                row.put("artist",(0 until artists.length()).joinToString(", ") { artists.getJSONObject(it).optString("name") })
                // Do not expose digest/paths/attempt ids to the WebView.
                row.put("acquisition",DownloadSources.snapshot(db,row)?:JSONObject.NULL)
                row.remove("digest");row.remove("attempt");row.remove("policy_generation");row.remove("unprotected_since")
                items.put(row)
            }
        }
        val count=db.rawQuery("SELECT count(*) FROM android_downloads WHERE state='ready'",null).use { it.moveToFirst();it.getInt(0) }
        val saved=db.rawQuery("SELECT coalesce(sum(size),0) FROM (SELECT digest,max(size) size FROM android_downloads WHERE state='ready' GROUP BY digest)",null).use {it.moveToFirst();it.getLong(0)}
        val pending=db.rawQuery("SELECT count(*) FROM android_downloads WHERE state IN ($cancelable)",null).use { it.moveToFirst();it.getInt(0) } + DownloadUpgrades.count(db)
        val total=db.rawQuery("SELECT count(*) FROM android_downloads WHERE state<>'removed'",null).use {it.moveToFirst();it.getInt(0)}
        return JSObject().apply { put("items",items);put("settings",prefs(db));put("source_settings",DownloadSources.settings(db));put("ready_count",count);put("pending_count",pending);put("saved_bytes",saved);put("next_offset",if(offset+items.length()<total)offset+items.length() else JSONObject.NULL);put("total",total) }
    }

    fun control(db: SQLiteDatabase, files: DownloadFiles, command: JSONObject): JSObject {
        val action=command.getString("action")
        val settings=prefs(db)
        when(action) {
            "read" -> return snapshot(db,files,command.getInt("offset"),command.getInt("limit"))
            "cancel_all" -> cancelAll(db)
            "enqueue", "retry", "cancel", "remove", "upgrade", "cancel_upgrade" -> {
                val requested=canonicalUuid(command.getString("recording_id"))
                val id=canonical(db,requested) ?: requested
                DownloadUpgrades.recoverOne(db,files,id)
                when(action) {
                    "upgrade" -> {require(canonical(db,id)!=null);DownloadUpgrades.start(db,files,id,command.optBoolean("allow_metered"))}
                    "cancel_upgrade" -> DownloadUpgrades.cancel(db,id)
                    "enqueue","retry" -> { require(canonical(db,id)!=null); enqueue(db,id,true,command.optBoolean("allow_metered"),id in activeCanonical(db,ProjectionReader.activeLikeIds(db)),settings.getLong("generation")) }
                    "cancel" -> db.execSQL("UPDATE android_downloads SET state='canceled',attempt=?,bytes=0,digest=NULL,size=0,error=NULL,updated=? WHERE recording_id=? AND state NOT IN ('ready','removed','removing','removing_auto')",arrayOf<Any?>(uuid(),now(),id))
                    "remove" -> {DownloadUpgrades.cancel(db,id);db.execSQL("UPDATE android_downloads SET state='removing',attempt=?,updated=? WHERE recording_id=? AND state='ready'",arrayOf<Any?>(uuid(),now(),id))}
                }
            }
            "enqueue_playlist" -> {
                val ids=activeCanonical(db,ProjectionPlaylist.recordingIds(db,canonicalUuid(command.getString("playlist_id"))))
                for(id in ids) enqueue(db,id,true,command.optBoolean("allow_metered"),false,settings.getLong("generation"))
            }
            "enqueue_release" -> {
                val release = canonicalUuid(command.getString("release_id"))
                val ids = if (command.has("recording_ids")) {
                    val tracks = command.getJSONArray("recording_ids")
                    require(tracks.length() in 1..1000)
                    (0 until tracks.length()).map { requireNotNull(canonical(db, tracks.getString(it))) }.toSet()
                } else activeCanonical(db,ProjectionBrowse.releaseTrackIds(db,release))
                require(ids.isNotEmpty())
                for(id in ids) enqueue(db,id,true,command.optBoolean("allow_metered"),false,settings.getLong("generation"))
            }
            "configure_sources" -> DownloadSources.configure(db,command)
            "configure" -> {
                val quota=command.getLong("quota_bytes")
                require(quota in (256L*1024*1024)..(200L*1024*1024*1024))
                val auto=command.getBoolean("auto_liked")
                val changed=auto!=settings.getBoolean("auto_liked")
                val generation=settings.getLong("generation")+if(changed)1 else 0
                db.execSQL("UPDATE download_preferences SET auto_liked=?,wifi_only=?,auto_cleanup=?,quota=?,generation=?",
                    arrayOf(if(auto)1 else 0,if(command.getBoolean("wifi_only"))1 else 0,if(command.getBoolean("auto_cleanup"))1 else 0,quota,generation))
                if(changed) {
                    if(!auto) {
                        val paused=mutableListOf<String>()
                        db.rawQuery("SELECT recording_id FROM android_downloads WHERE manual=0 AND state NOT IN ('ready','removed','canceled','removing','removing_auto')",null).use {c->while(c.moveToNext())paused.add(c.getString(0))}
                        for(id in paused)db.execSQL("UPDATE android_downloads SET state='paused',attempt=?,bytes=0,digest=NULL,size=0,mime=NULL WHERE recording_id=?",arrayOf<Any?>(uuid(),id))
                    }
                }
                if (!command.getBoolean("auto_cleanup")) db.execSQL("UPDATE android_downloads SET unprotected_since=NULL")
            }
            else -> error("invalid control")
        }
        DownloadSources.prune(db)
        return snapshot(db,files)
    }

    private fun claim(db: SQLiteDatabase, metered: Boolean): JSObject {
        val settings=prefs(db)
        val args=arrayOf(now().toString(),if(metered && settings.getBoolean("wifi_only"))"1" else "0")
        val job=db.rawQuery("""SELECT * FROM android_downloads WHERE state IN ('removing','removing_auto','queued','downloading','retry','waiting_storage')
            AND not_before<=? AND (state LIKE 'removing%' OR CAST(? AS INTEGER)=0 OR allow_metered=1)
            ORDER BY CASE WHEN state LIKE 'removing%' THEN 0 WHEN state='downloading' THEN 1 WHEN manual=1 THEN 2 ELSE 3 END,updated LIMIT 1""",args).use { if(it.moveToFirst())rowJson(it) else null }
        if(job!=null) DownloadSources.enrichJob(db,job)
        if(job!=null) job.put("metered_ok",!settings.getBoolean("wifi_only") || job.getInt("allow_metered")==1)
        if(job!=null && !job.getString("state").startsWith("removing")) db.execSQL("UPDATE android_downloads SET state='downloading' WHERE recording_id=?",arrayOf<Any?>(job.getString("recording_id")))
        val pending=db.rawQuery("SELECT count(*) FROM android_downloads WHERE state IN ('queued','downloading','retry','waiting_storage','waiting_wifi','removing','removing_auto')",null).use {it.moveToFirst();it.getInt(0)}
        val waitingWifi=db.rawQuery("SELECT count(*) FROM android_downloads WHERE state='waiting_wifi'",null).use{it.moveToFirst();it.getInt(0)}
        val next=job?:DownloadUpgrades.claim(db,metered,settings.getBoolean("wifi_only"))
        return JSObject().apply {put("job",next?:JSONObject.NULL);put("pending",pending+DownloadUpgrades.count(db));put("waiting_wifi",waitingWifi+DownloadUpgrades.count(db,true))}
    }

    fun work(db: SQLiteDatabase, files: DownloadFiles, device: String, command: JSONObject): JSObject {
        val action=command.getString("action")
        if(action=="reconcile"){reconcile(db,files,device,command.getBoolean("metered"));DownloadSources.prune(db);return JSObject()}
        if(action=="claim")return claim(db,command.getBoolean("metered"))
        if(action=="flac_check")return DownloadUpgrades.nextCheck(db)
        if(action=="cleanup_claim"){
            val job=db.rawQuery("SELECT * FROM android_downloads WHERE state IN ('removing','removing_auto') AND not_before<=? ORDER BY updated LIMIT 1",arrayOf(now().toString())).use{if(it.moveToFirst())rowJson(it)else null}
            return JSObject().apply{put("job",job?:JSONObject.NULL)}
        }
        if(action=="artwork_claim"){
            val release=db.rawQuery("SELECT release_id FROM download_artwork WHERE not_before<=? ORDER BY not_before LIMIT 1",arrayOf(now().toString())).use{if(it.moveToFirst())it.getString(0)else null}
            if(release!=null)db.execSQL("UPDATE download_artwork SET not_before=? WHERE release_id=?",arrayOf<Any?>(now()+60*60*1000,release))
            return JSObject().apply{put("release_id",release?:JSONObject.NULL)}
        }
        val id=canonicalUuid(command.getString("recording_id"))
        val row=loadRow(db,id) ?: return JSObject().apply {put("stale",true)}
        if(action=="flac_checked"){
            DownloadUpgrades.checked(db,files,id,command)
            return JSObject()
        }
        if(action=="corrupt") {
            if(row.getString("state")=="ready"){
                DownloadUpgrades.cancel(db,id)
                db.execSQL("UPDATE android_downloads SET state='queued',attempt=?,bytes=0,digest=NULL,size=0,mime=NULL,error='AUDIO_LOCAL_CORRUPT',updated=? WHERE recording_id=?",arrayOf<Any?>(uuid(),now(),id))
                report(db,device,id,"missing")
            }
            return JSObject()
        }
        val attempt=canonicalUuid(command.getString("attempt"))
        DownloadUpgrades.work(db,files,id,attempt,command)?.let{return it}
        if(row.getString("attempt")!=attempt || row.getString("state") in setOf("canceled","paused","removed"))return JSObject().apply {put("stale",true)}
        when(action) {
            "acquisition_check" -> {
                val settings=prefs(db)
                if(row.getString("state")!="downloading" || row.getInt("manual")==0)
                    return JSObject().apply{put("stale",true)}
                if(command.getBoolean("metered") && settings.getBoolean("wifi_only") && row.getInt("allow_metered")==0)
                    return JSObject().apply{put("waiting_wifi",true)}
                val request=DownloadSources.request(db,attempt)?:return JSObject().apply{put("stale",true)}
                return JSObject().apply{put("request",request)}
            }
            "acquisition_accepted" -> DownloadSources.acknowledge(db,attempt,command.getJSONObject("diagnostics"))
            "acquisition_status" -> DownloadSources.status(db,attempt,command.getJSONObject("diagnostics"))
            "prepare" -> {
                val digest=command.getString("digest")
                val size=command.getLong("size")
                val mime=command.getString("mime")
                require(digest.matches(Regex("[0-9a-f]{64}")) && size>0 && mime in setOf("audio/flac","audio/mpeg","audio/mp4","audio/aac","audio/wav","audio/ogg"))
                val changed=row.optString("digest")!=digest || row.getLong("size")!=size || row.optString("mime")!=mime
                val used=db.rawQuery("SELECT coalesce(sum(size),0) FROM (SELECT digest,max(size) size FROM (SELECT digest,size FROM android_downloads WHERE recording_id<>? AND state IN ('ready','downloading','retry','waiting_wifi','waiting_storage') UNION ALL SELECT digest,size FROM download_upgrades WHERE state IN ('queued','downloading','retry','waiting_wifi','waiting_storage')) WHERE digest IS NOT NULL AND digest<>? GROUP BY digest)",arrayOf(id,digest)).use {it.moveToFirst();it.getLong(0)}
                val quota=prefs(db).getLong("quota_bytes")
                val bytes=if(changed)0L else row.getLong("bytes")
                // Shared content already verified on disk may be reused, but the
                // logical object size still counts once against managed quota.
                if(size>quota || used>quota-size || files.usable()<RESERVE+maxOf(0,size-bytes-minOf(size,files.readyObjectBytes(digest)))) {
                    db.execSQL("UPDATE android_downloads SET state='failed',error='DOWNLOAD_NO_SPACE',updated=? WHERE recording_id=?",arrayOf<Any?>(now(),id))
                    return JSObject().apply {put("error","DOWNLOAD_NO_SPACE")}
                }
                db.execSQL("UPDATE android_downloads SET digest=?,size=?,mime=?,duration=?,bytes=?,state='downloading',error=NULL WHERE recording_id=?",
                    arrayOf<Any?>(digest,size,mime,if(command.isNull("duration"))null else command.getLong("duration"),bytes,id))
                return JSObject().apply {put("job",loadRow(db,id))}
            }
            "progress" -> {
                val bytes=command.getLong("bytes")
                check(bytes in row.getLong("bytes")..row.getLong("size") && row.getString("state")=="downloading")
                db.execSQL("UPDATE android_downloads SET bytes=?,updated=? WHERE recording_id=?",arrayOf<Any?>(bytes,now(),id))
            }
            "complete" -> {
                check(row.getLong("bytes")==row.getLong("size"))
                files.publish(row)
                check(files.hasReady(id,row))
                db.execSQL("UPDATE android_downloads SET state='ready',error=NULL,not_before=0,updated=?,unprotected_since=NULL WHERE recording_id=?",arrayOf<Any?>(now(),id))
                report(db,device,id,"available")
                val release=ProjectionBrowse.recordingReleaseId(db,id)
                if(!files.artwork.has(release ?: id))files.artwork.embedded(id,release)
                release?.let{if(!files.artwork.has(it))db.execSQL("INSERT OR IGNORE INTO download_artwork(release_id) VALUES(?)",arrayOf<Any?>(it))}
            }
            "reset" -> db.execSQL("UPDATE android_downloads SET bytes=0 WHERE recording_id=?",arrayOf<Any?>(id))
            "waiting_wifi" -> db.execSQL("UPDATE android_downloads SET state='waiting_wifi',not_before=0,error=NULL WHERE recording_id=?",arrayOf<Any?>(id))
            "waiting" -> db.execSQL("UPDATE android_downloads SET state='waiting_storage',error=NULL,not_before=?,updated=? WHERE recording_id=?",arrayOf<Any?>(now()+60_000,now(),id))
            "failed" -> {
                val code=command.getString("code")
                require(code.matches(Regex("[A-Z_]{1,64}")))
                db.execSQL("UPDATE android_downloads SET state=?,error=?,not_before=?,updated=? WHERE recording_id=?",arrayOf<Any?>(if(command.getBoolean("retryable"))"retry" else "failed",code,now()+60_000,now(),id))
            }
            "removed" -> {
                check(row.getString("state") in setOf("removing","removing_auto"))
                if(row.getString("state")=="removing_auto") {
                    val safe=protected(db,activeCanonical(db,ProjectionReader.activeLikeIds(db)))
                    if(safe==null || id in safe || !prefs(db).getBoolean("auto_cleanup")) {
                        db.execSQL("UPDATE android_downloads SET state='ready',unprotected_since=NULL WHERE recording_id=?",arrayOf<Any?>(id))
                        return JSObject()
                    }
                }
                if(!files.remove(id,row.optString("digest").takeIf{it.isNotBlank()})) {db.execSQL("UPDATE android_downloads SET not_before=?,error='DOWNLOAD_IN_USE' WHERE recording_id=?",arrayOf<Any?>(now()+30_000,id));return JSObject()}
                db.execSQL("UPDATE android_downloads SET state='removed',bytes=0,digest=NULL,size=0,mime=NULL,error=NULL,updated=?,unprotected_since=NULL WHERE recording_id=?",arrayOf<Any?>(now(),id))
                report(db,device,id,"removed")
            }
            else -> error("invalid download work")
        }
        return JSObject()
    }
}
