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
    private fun wav(rate:Int=44100):ByteArray {
        val samples=rate*2; val bytes=samples*2
        return ByteBuffer.allocate(44+bytes).order(ByteOrder.LITTLE_ENDIAN).apply{
            put("RIFF".toByteArray());putInt(36+bytes);put("WAVEfmt ".toByteArray())
            putInt(16);putShort(1);putShort(1);putInt(rate);putInt(rate*2);putShort(2);putShort(16)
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

    @Test fun sourcePreferenceIsDurableScopedAndCapturedOnNewAttempts(){
        activate()
        try {
            val first=UUID.randomUUID().toString();val second=UUID.randomUUID().toString();val third=UUID.randomUUID().toString()
            seed(first,second,third)
            val order=JSONArray(listOf("flacora","monochrome","bandcamp","netease","hitmos_fm","soundcloud","youtube"))
            fun choices(inherit:Boolean,enabled:JSONArray)=control(command("configure_sources").put("inherit_server",inherit).put("order",order).put("enabled",enabled))
            assertTrue(read().getJSONObject("source_settings").getBoolean("inherit_server"))
            choices(false,JSONArray(listOf("monochrome","flacora")))
            assertEquals("""["flacora","monochrome"]""",read().getJSONObject("source_settings").getJSONArray("enabled").toString())
            enqueue(first)
            choices(false,JSONArray())
            val old=checkNotNull(claim(false))
            assertEquals(first,old.getString("recording_id"))
            assertEquals("""["flacora","monochrome"]""",old.getJSONArray("source_preferences").toString())
            val operation=old.getString("acquisition_operation")
            assertFalse(old.getBoolean("acquisition_accepted"))
            val checked=work(jobCommand("acquisition_check",old).put("metered",false)).getJSONObject("request")
            assertEquals(operation,checked.getString("operation_id"))
            assertEquals(first,checked.getString("recording_id"))
            assertEquals("""["flacora","monochrome"]""",checked.getJSONArray("source_preferences").toString())
            assertTrue(work(jobCommand("acquisition_check",old).put("metered",true)).getBoolean("waiting_wifi"))
            work(jobCommand("acquisition_accepted",old).put("diagnostics",JSONObject().put("accepted",true)
                .put("status","queued").put("source_preferences",JSONArray(listOf("flacora")))))
            work(jobCommand("acquisition_status",old).put("diagnostics",JSONObject().put("job",JSONObject()
                .put("status","running").put("provider","flacora").put("stage","downloading"))))
            val claimedAgain=checkNotNull(claim(false))
            assertTrue(claimedAgain.getBoolean("acquisition_accepted"))
            assertEquals(operation,claimedAgain.getString("acquisition_operation"))
            val visible=row(first).getJSONObject("acquisition")
            assertTrue(visible.getBoolean("accepted"))
            assertFalse(visible.has("operation_id"))
            assertEquals("flacora",visible.getJSONObject("diagnostics").getJSONObject("status").getJSONObject("job").getString("provider"))
            assertEquals("""["flacora"]""",visible.getJSONObject("diagnostics").getJSONObject("submission").getJSONArray("source_preferences").toString())
            // Existing verified copy remains available irrespective of settings.
            val bytes=wav();finish(prepare(old,bytes),bytes)
            assertEquals("ready",row(first).getString("state"))
            assertTrue(row(first).getJSONObject("acquisition").getBoolean("storage_ready"))
            enqueue(first)
            assertNull(claim(false))
            enqueue(second)
            val empty=checkNotNull(claim(false))
            assertEquals(0,empty.getJSONArray("source_preferences").length())
            control(command("cancel").put("recording_id",second))
            assertTrue(work(jobCommand("acquisition_check",empty).put("metered",false)).getBoolean("stale"))
            choices(true,JSONArray())
            enqueue(third)
            assertTrue(checkNotNull(claim(false)).isNull("source_preferences"))
            // Another profile is a separate device-local settings domain.
            val other=PlaybackProfile(UUID.randomUUID().toString(),UUID.randomUUID().toString())
            val otherRoot=File(File(File(context.noBackupFilesDir,"profiles"),other.server),other.account)
            try {
                val snapshot=AccountProjection(context).run(JSObject().apply{
                    put("server",other.server);put("account",other.account);put("device",device)
                    put("action","downloads_control");put("command",command("read").put("offset",0).put("limit",30))
                })
                assertTrue(snapshot.getJSONObject("source_settings").getBoolean("inherit_server"))
                assertEquals(7,snapshot.getJSONObject("source_settings").getJSONArray("enabled").length())
            }finally{otherRoot.deleteRecursively()}
        }finally{cleanup()}
    }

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

    @Test fun cancelAllFencesAttemptsAndPreservesSavedAudioAcrossPages(){
        activate()
        try {
            val ready=UUID.randomUUID().toString()
            val pending=List(32){UUID.randomUUID().toString()}
            seed(ready,*pending.toTypedArray())
            val original=wav(22050);enqueue(ready)
            finish(prepare(checkNotNull(claim()),original),original)
            pending.forEach{enqueue(it)}
            val active=checkNotNull(claim())
            control(command("upgrade").put("recording_id",ready).put("allow_metered",false))
            assertEquals(33,read().getInt("pending_count"))
            control(command("cancel_all"))
            assertEquals(0,read().getInt("pending_count"))
            val all=control(command("read").put("offset",0).put("limit",100)).getJSONArray("items")
            assertEquals(33,all.length())
            for(i in 0 until all.length()) {
                val row=all.getJSONObject(i)
                if(row.getString("recording_id")==ready) {
                    assertEquals("ready",row.getString("state"))
                    assertEquals("canceled",row.getJSONObject("upgrade").getString("state"))
                } else assertEquals("canceled",row.getString("state"))
            }
            assertTrue(work(jobCommand("progress",active).put("bytes",1)).getBoolean("stale"))
            assertNull(claim())
            assertEquals(sha(original),checkNotNull(VerifiedLocalAudio(context).find(PlaybackAddress(profile,ready,ready))).asset.digest)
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

    @Test fun measuredQualityNeverDowngradesOrReplacesEqual(){
        val mp3=DownloadQuality("mp3",44100,2,null,320000)
        val cd=DownloadQuality("flac",44100,2,16,280000)
        val hires=DownloadQuality("flac",96000,2,24,900000)
        assertTrue(cd.improves(mp3))
        assertTrue(hires.improves(cd))
        assertFalse(mp3.improves(cd))
        assertFalse(cd.improves(cd))
        assertFalse(cd.improves(hires))
        assertFalse(cd.copy(channels=1).improves(mp3))
        assertFalse(cd.copy(bitDepth=null).improves(cd))
        assertFalse(cd.copy(sampleRate=22050).improves(mp3))
        assertFalse(DownloadQuality("aac",44100,2,null,192000).improves(mp3))
        assertTrue(mp3.improves(mp3.copy(bitrate=128000)))
    }

    @Test fun importedFlacRefreshRequiresTheExactTargetAndKeepsReadyAudio(){
        activate()
        try{
            val id=UUID.randomUUID().toString()
            seed(id)
            val original=wav(22050)
            enqueue(id)
            finish(prepare(checkNotNull(claim()),original),original)
            val check=work(command("flac_check"))
            assertEquals(id,check.getString("recording_id"))
            assertEquals(sha(original),check.getString("baseline"))
            work(check.put("action","flac_checked").put("target","a".repeat(64)))
            val job=checkNotNull(claim())
            val result=work(jobCommand("prepare",job).put("digest","b".repeat(64))
                .put("mime","audio/flac").put("size",1000))
            assertTrue(result.getBoolean("done"))
            assertEquals("ready",row(id).getString("state"))
            assertFalse(work(command("flac_check")).has("recording_id"))
        }finally{cleanup()}
    }

    @Test fun upgradeKeepsOldUntilVerifiedBetterAndNeverDowngrades(){
        activate()
        try{
            val id=UUID.randomUUID().toString();seed(id)
            val original=wav(22050);enqueue(id)
            finish(prepare(checkNotNull(claim()),original),original)
            val address=PlaybackAddress(profile,id,id)
            val old=checkNotNull(VerifiedLocalAudio(context).find(address))
            assertEquals(sha(original),old.asset.digest)
            val better=wav(44100)
            control(command("upgrade").put("recording_id",id).put("allow_metered",false))
            val candidate=prepare(checkNotNull(claim()),better)
            files.append(candidate.getString("attempt"),0,better,true)
            work(jobCommand("progress",candidate).put("bytes",better.size))
            // A live loader retains the verified old object and inventory.
            VerifiedLocalAudio(context).open(old,AudioRange.resolve(old.asset.size,0,20)).use{
                assertThrows(PlaybackFailure::class.java){work(jobCommand("complete",candidate))}
                assertEquals(sha(original),checkNotNull(VerifiedLocalAudio(context).find(address)).asset.digest)
                assertEquals("ready",row(id).getString("state"))
            }
            work(jobCommand("complete",candidate))
            assertEquals("complete",row(id).getJSONObject("upgrade").getString("state"))
            assertEquals(sha(better),checkNotNull(VerifiedLocalAudio(context).find(address)).asset.digest)
            // Even after the old object would be reusable, the measured
            // poorer candidate cannot replace the better local file.
            control(command("upgrade").put("recording_id",id).put("allow_metered",false))
            finish(prepare(checkNotNull(claim()),original),original)
            assertEquals("not_better",row(id).getJSONObject("upgrade").getString("state"))
            assertEquals(sha(better),checkNotNull(VerifiedLocalAudio(context).find(address)).asset.digest)
            assertEquals(1,read().getInt("ready_count"))
            work(command("reconcile").put("metered",false))
            assertFalse(old.file.exists())
        }finally{cleanup()}
    }

    @Test fun upgradeRecoversAfterManifestPublicationBeforeSqliteCommit(){
        activate()
        try{
            val id=UUID.randomUUID().toString();seed(id)
            val original=wav(22050);enqueue(id)
            finish(prepare(checkNotNull(claim()),original),original)
            val address=PlaybackAddress(profile,id,id)
            val old=checkNotNull(VerifiedLocalAudio(context).find(address))
            control(command("upgrade").put("recording_id",id).put("allow_metered",false))
            val better=wav(44100)
            val candidate=prepare(checkNotNull(claim()),better)
            files.append(candidate.getString("attempt"),0,better,true)
            work(jobCommand("progress",candidate).put("bytes",better.size))
            val db=android.database.sqlite.SQLiteDatabase.openDatabase(File(root,"library.sqlite").path,null,android.database.sqlite.SQLiteDatabase.OPEN_READWRITE)
            db.use{
                val prior=checkNotNull(DownloadStore.loadRow(it,id))
                val complete=JSONObject(candidate.toString()).put("bytes",better.size)
                // Publish precisely as the real worker would, but leave the
                // SQLite transaction uncommitted (simulated process death).
                assertTrue(files.publishUpgrade(prior,complete))
            }
            assertTrue(old.file.exists())
            assertEquals(sha(better),checkNotNull(VerifiedLocalAudio(context).find(address)).asset.digest)
            work(command("reconcile").put("metered",false))
            assertEquals("complete",row(id).getJSONObject("upgrade").getString("state"))
            assertTrue(old.file.exists())
            work(command("reconcile").put("metered",false))
            assertFalse(old.file.exists())
            assertEquals(sha(better),checkNotNull(VerifiedLocalAudio(context).find(address)).asset.digest)
        }finally{cleanup()}
    }

    @Test fun notificationSwitchesFromPreparingToCurrentTrackProgress(){
        val notification=DownloadNotification(context)
        val preparing=notification.preparing()
        assertTrue(preparing.notification.extras.getBoolean(android.app.Notification.EXTRA_PROGRESS_INDETERMINATE))
        val half=notification.progress(512,1024)
        assertEquals(preparing.notificationId,half.notificationId)
        assertEquals(android.content.pm.ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,half.foregroundServiceType)
        assertEquals(50,half.notification.extras.getInt(android.app.Notification.EXTRA_PROGRESS))
        assertEquals(100,half.notification.extras.getInt(android.app.Notification.EXTRA_PROGRESS_MAX))
        assertFalse(half.notification.extras.getBoolean(android.app.Notification.EXTRA_PROGRESS_INDETERMINATE))
        assertNotNull(half.notification.contentIntent)
        val done=notification.progress(1024,1024)
        assertEquals(100,done.notification.extras.getInt(android.app.Notification.EXTRA_PROGRESS))
    }

    @Test fun actualWorkManagerProfileRegistrationIsUniqueAndCancelable(){
        val manager=androidx.work.WorkManager.getInstance(context)
        val name="meowwave-download-${profile.server}-${profile.account}"
        val seconds=java.util.concurrent.TimeUnit.SECONDS
        try{
            DownloadScheduler.activate(context,profile)
            val first=manager.getWorkInfosForUniqueWork("$name-periodic").get(10,seconds)
            assertEquals(1,first.size)
            assertEquals(1,manager.getWorkInfosForUniqueWork("$name-maintenance").get(10,seconds).size)
            DownloadScheduler.activate(context,profile)
            val second=manager.getWorkInfosForUniqueWork("$name-periodic").get(10,seconds)
            assertEquals(first.single().id,second.single().id)
            repeat(2) { DownloadScheduler.waitForStorage(context,profile,false) }
            val pending=manager.getWorkInfosForUniqueWork("$name-pending").get(10,seconds).single()
            assertEquals(60_000L,pending.initialDelayMillis)
            DownloadScheduler.waitForStorage(context,profile,true)
            assertEquals(2,manager.getWorkInfosForUniqueWork("$name-pending").get(10,seconds).size)
        }finally{
            DownloadScheduler.cancel(context,profile)
        }
        // Query through the real WorkManager database/operation ordering.
        assertTrue(manager.getWorkInfosForUniqueWork("$name-periodic").get(10,seconds).all{it.state.isFinished})
        assertTrue(manager.getWorkInfosForUniqueWork("$name-maintenance").get(10,seconds).all{it.state.isFinished})
        assertTrue(manager.getWorkInfosForUniqueWork("$name-pending").get(10,seconds).all{it.state.isFinished})
    }

    @Test fun httpsRangeTruncationAndBadEtagResumeVerifiedOffline(){
        activate()
        try{
            val id=UUID.randomUUID().toString();seed(id)
            val data=wav(); val first=16_384
            enqueue(id); val job=prepare(checkNotNull(claim()),data)
            StorageRangeFixture(InstrumentationRegistry.getInstrumentation().context,data,sha(data),first).use{server->
                assertThrows(java.io.IOException::class.java){server.read(0,first)}
                assertEquals(0L,row(id).getLong("bytes"))
                val head=server.read(0,first)
                files.append(job.getString("attempt"),0,head,true)
                work(jobCommand("progress",job).put("bytes",first))
                assertThrows(PlaybackFailure::class.java){server.read(first,data.size-first)}
                val resumed=checkNotNull(claim())
                assertEquals(first.toLong(),resumed.getLong("bytes"))
                val tail=server.read(first,data.size-first)
                files.append(resumed.getString("attempt"),first.toLong(),tail,false)
                work(jobCommand("progress",resumed).put("bytes",data.size))
                work(jobCommand("complete",resumed))
                server.complete()
            }
            // The HTTPS server is now gone; playback reads the validated
            // app-private object without contacting any network source.
            val address=PlaybackAddress(profile,id,id)
            val local=checkNotNull(VerifiedLocalAudio(context).find(address))
            VerifiedLocalAudio(context).open(local,AudioRange.resolve(local.asset.size,0,20)).use{
                val actual=ByteArray(20)
                assertEquals(20,it.read(actual,0,20));assertArrayEquals(data.copyOfRange(0,20),actual)
            }
        }finally{cleanup()}
    }

    @Test fun manualAndLikedRequestsNeverUseStorageSyncOutbox(){
        activate()
        try{
            val a=UUID.randomUUID().toString();val b=UUID.randomUUID().toString();seed(a,b)
            enqueue(a)
            control(command("configure").put("auto_liked",true).put("wifi_only",true)
                .put("auto_cleanup",false).put("quota_bytes",DownloadStore.DEFAULT_QUOTA))
            projection("enqueue_like",JSONObject().put("entity_id",b).put("op_id",UUID.randomUUID().toString()).put("active",true))
            work(command("reconcile").put("metered",false))
            assertEquals("queued",row(b).getString("state"))
            assertTrue(row(b).isNull("acquisition")) // auto-liked never creates a global manual request
            assertFalse(row(a).isNull("acquisition")) // explicit download records native intent, outside sync
            val job=checkNotNull(claim())
            work(jobCommand("waiting",job)) // missing ready object, not a population intent
            assertEquals("waiting_storage",row(job.getString("recording_id")).getString("state"))
            val db=android.database.sqlite.SQLiteDatabase.openDatabase(File(root,"library.sqlite").path,null,android.database.sqlite.SQLiteDatabase.OPEN_READWRITE)
            db.use{
                // Upgrade of the earlier test APK must drop any old population intent.
                ProjectionOutbox.enqueue(it,"storage_audio",a,UUID.randomUUID().toString(),0,JSONObject().put("action","explicit"))
            }
            val operations=projection("pending").getJSONArray("operations")
            val kinds=(0 until operations.length()).map{operations.getJSONObject(it).getString("kind")}
            assertTrue("like" in kinds)
            assertFalse("storage_audio" in kinds)
            assertEquals("waiting_storage",row(job.getString("recording_id")).getString("state"))
            enqueue(b) // a later explicit request can promote the existing auto row
            assertFalse(row(b).isNull("acquisition"))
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
