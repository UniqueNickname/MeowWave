package app.meowwave.client

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.tauri.plugin.JSObject
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.util.UUID

@RunWith(AndroidJUnit4::class)
class DownloadNativeTest {
    private val context=InstrumentationRegistry.getInstrumentation().targetContext
    private val profile=PlaybackProfile(UUID.randomUUID().toString(),UUID.randomUUID().toString())
    private val device=UUID.randomUUID().toString()
    private val root=File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account)
    private val files=DownloadFiles(context,profile)
    private fun projection(action:String,args:JSONObject=JSONObject())=AccountProjection(context).run(JSObject(args.toString()).apply{
        put("server",profile.server);put("account",profile.account);put("device",device);put("action",action)
    })
    private fun command(action:String)=JSONObject().put("action",action)
    private fun control(data:JSONObject)=projection("downloads_control",JSONObject().put("command",data))
    private fun work(data:JSONObject)=projection("downloads_work",JSONObject().put("command",data))
    private fun jobCommand(action:String,job:JSONObject)=command(action).put("recording_id",job.getString("recording_id")).put("attempt",job.getString("attempt"))
    private fun activate(){
        PlaybackOwnership.publish(JSONObject().put("session",JSONObject().put("server",profile.server)
            .put("user",JSONObject().put("id",profile.account).put("status","active"))).toString())
    }
    private fun seed(vararg ids:String){
        val request=UUID.randomUUID().toString()
        val snapshot=UUID.randomUUID().toString()
        projection("begin",JSONObject().put("request_id",request))
        projection("opened",JSONObject().put("request_id",request).put("snapshot_id",snapshot).put("snapshot_cursor","watermark"))
        val rows=JSONArray(ids.map{ id->JSONObject().put("kind","recording").put("key",id).put("version",1)
            .put("payload",JSONObject().put("id",id).put("title","WAV fixture").put("duration_ms",2000).put("artists",JSONArray()))
            .put("playlist_id",JSONObject.NULL) })
        projection("stage",JSONObject().put("snapshot_id",snapshot).put("rows",rows).put("bytes",256*ids.size)
            .put("expected_count",0).put("expected_page",JSONObject.NULL).put("next_page",JSONObject.NULL))
    }
    private fun wav():ByteArray {
        val samples=44100*2; val bytes=samples*2
        return ByteBuffer.allocate(44+bytes).order(ByteOrder.LITTLE_ENDIAN).apply{
            put("RIFF".toByteArray());putInt(36+bytes);put("WAVEfmt ".toByteArray())
            putInt(16);putShort(1);putShort(1);putInt(44100);putInt(88200);putShort(2);putShort(16)
            put("data".toByteArray());putInt(bytes)
        }.array()
    }
    private fun sha(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02x".format(it.toInt() and 0xff)}
    private fun enqueue(id:String,metered:Boolean=false)=control(command("enqueue").put("recording_id",id).put("allow_metered",metered))
    private fun claim(metered:Boolean=false)=work(command("claim").put("metered",metered)).optJSONObject("job")
    private fun prepare(job:JSONObject,data:ByteArray)=work(jobCommand("prepare",job).put("digest",sha(data)).put("size",data.size)
        .put("mime","audio/wav").put("duration",2000)).getJSONObject("job")
    private fun read()=control(command("read").put("offset",0).put("limit",30))
    private fun row(id:String):JSONObject {
        val rows=read().getJSONArray("items")
        for(i in 0 until rows.length())if(rows.getJSONObject(i).getString("recording_id")==id)return rows.getJSONObject(i)
        error("missing row")
    }
    private fun finish(job:JSONObject,data:ByteArray){
        if(!files.reusable(job))files.append(job.getString("attempt"),0,data,true)
        work(jobCommand("progress",job).put("bytes",data.size))
        work(jobCommand("complete",job))
    }
    private fun cleanup(){PlaybackOwnership.publish(null);root.deleteRecursively()}

    @Test fun durableQueueWifiAndCancelSuppressOldAttempt(){
        activate()
        try {
            val id=UUID.randomUUID().toString();seed(id)
            enqueue(id)
            work(command("reconcile").put("metered",true))
            assertNull(claim(true))
            assertEquals("waiting_wifi",row(id).getString("state"))
            control(command("retry").put("recording_id",id).put("allow_metered",true))
            work(command("reconcile").put("metered",true))
            val old=checkNotNull(claim(true))
            control(command("cancel").put("recording_id",id))
            assertTrue(work(jobCommand("progress",old).put("bytes",1)).getBoolean("stale"))
            assertEquals("canceled",row(id).getString("state"))
            assertNull(claim(false))
        }finally{cleanup()}
    }

    @Test fun partialCrashTailShaAndSharedObjectRemovalRespectLease(){
        activate()
        try {
            val a=UUID.randomUUID().toString();val b=UUID.randomUUID().toString();seed(a,b)
            val data=wav()
            enqueue(a)
            val job=prepare(checkNotNull(claim()),data)
            val chunk=5000
            files.append(job.getString("attempt"),0,data.copyOfRange(0,chunk),true)
            work(jobCommand("progress",job).put("bytes",chunk))
            // A crash after fsync but before DB commit: truncate uncommitted tail.
            files.append(job.getString("attempt"),chunk.toLong(),ByteArray(500){1},false)
            val reopened=checkNotNull(claim())
            assertEquals(chunk.toLong(),reopened.getLong("bytes"))
            files.append(job.getString("attempt"),chunk.toLong(),data.copyOfRange(chunk,data.size),false)
            work(jobCommand("progress",job).put("bytes",data.size))
            work(jobCommand("complete",job))
            enqueue(b)
            val duplicate=prepare(checkNotNull(claim()),data)
            assertTrue(files.reusable(duplicate))
            finish(duplicate,data)
            assertEquals(2,read().getInt("ready_count"))
            assertEquals(data.size.toLong(),read().getLong("saved_bytes"))
            val local=checkNotNull(VerifiedLocalAudio(context).find(PlaybackAddress(profile,a,a)))
            val stream=VerifiedLocalAudio(context).open(local,AudioRange.resolve(local.asset.size,0,20))
            stream.use {
                control(command("remove").put("recording_id",a))
                val deleting=checkNotNull(claim())
                work(jobCommand("removed",deleting))
                assertEquals("removing",row(a).getString("state"))
                assertTrue(local.file.exists())
            }
            // Explicit removal is idempotent and does not delete the shared B asset.
            // The lease releases on stream close; delayed removal is retried
            // by the worker. Use the actual persisted attempt for this check.
            val db=android.database.sqlite.SQLiteDatabase.openDatabase(File(root,"library.sqlite").path,null,android.database.sqlite.SQLiteDatabase.OPEN_READWRITE)
            db.use{it.execSQL("UPDATE android_downloads SET not_before=0 WHERE recording_id=?",arrayOf(a))}
            work(jobCommand("removed",checkNotNull(claim())))
            assertEquals(1,read().getInt("ready_count"))
            assertNotNull(VerifiedLocalAudio(context).find(PlaybackAddress(profile,b,b)))
            assertTrue(local.file.exists())
        }finally{cleanup()}
    }

    @Test fun retentionRechecksProtectionBeforeRemoving(){
        activate()
        try{
            val id=UUID.randomUUID().toString();seed(id);enqueue(id)
            val job=prepare(checkNotNull(claim()),wav());finish(job,wav())
            val db=android.database.sqlite.SQLiteDatabase.openDatabase(File(root,"library.sqlite").path,null,android.database.sqlite.SQLiteDatabase.OPEN_READWRITE)
            db.use{
                val now=System.currentTimeMillis()
                it.execSQL("UPDATE download_preferences SET last_wall=?",arrayOf(now-1000))
                it.execSQL("UPDATE android_downloads SET unprotected_since=? WHERE recording_id=?",arrayOf<Any>(now-DownloadStore.RETENTION-1000,id))
            }
            work(command("reconcile").put("metered",false))
            assertEquals("removing_auto",row(id).getString("state"))
            val deleting=checkNotNull(claim())
            projection("enqueue_like",JSONObject().put("entity_id",id).put("op_id",UUID.randomUUID().toString()).put("active",true))
            work(jobCommand("removed",deleting))
            assertEquals("ready",row(id).getString("state"))
            assertNotNull(VerifiedLocalAudio(context).find(PlaybackAddress(profile,id,id)))
        }finally{cleanup()}
    }

    @Test fun corruptFileCannotBePublished(){
        activate()
        try{
            val id=UUID.randomUUID().toString();seed(id);enqueue(id)
            val data=wav(); val job=prepare(checkNotNull(claim()),data)
            val bad=data.copyOf().apply{this[100]=12}
            files.append(job.getString("attempt"),0,bad,true)
            work(jobCommand("progress",job).put("bytes",bad.size))
            assertThrows(PlaybackFailure::class.java){work(jobCommand("complete",job))}
            assertEquals(0,read().getInt("ready_count"))
            assertNull(VerifiedLocalAudio(context).find(PlaybackAddress(profile,id,id)))
        }finally{cleanup()}
    }
}
