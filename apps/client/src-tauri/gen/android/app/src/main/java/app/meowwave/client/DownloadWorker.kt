package app.meowwave.client

import android.content.Context
import android.net.ConnectivityManager
import android.os.SystemClock
import androidx.work.Worker
import androidx.work.WorkerParameters
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.locks.ReentrantLock

/** Bounded interruptible batch. Durable per-recording offsets belong to
 * SQLite, not WorkManager Data; each chunk obtains a fresh scoped ticket. */
internal class DownloadWorker(context: Context, params: WorkerParameters): Worker(context,params) {
    private val bridge=PlaybackAccountBridge(applicationContext)
    private lateinit var profile: PlaybackProfile
    private lateinit var files: DownloadFiles
    private var retryAfter=0L
    private val notification=DownloadNotification(applicationContext)
    private var nextUpdate=0L
    private var notifiedAttempt:String?=null

    private fun promote(info:androidx.work.ForegroundInfo):Boolean {
        return try {
            setForegroundAsync(info).get()
            true
        } catch (_:java.util.concurrent.ExecutionException) {
            // Android can deny foreground promotion when scheduled work starts in the background.
            nextUpdate=Long.MAX_VALUE
            false
        }
    }

    private fun showProgress(batch:DownloadBatch,attempt:String,bytes:Long,size:Long) {
        val now=SystemClock.elapsedRealtime()
        if(isStopped || nextUpdate==Long.MAX_VALUE || (attempt==notifiedAttempt && now<nextUpdate && bytes<size))return
        if(promote(notification.progress(bytes,size))){
            batch.enteredForeground()
            notifiedAttempt=attempt
            nextUpdate=now+1000
        }
    }
    private val network=applicationContext.getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager

    private fun request(action:String, fields:JSONObject=JSONObject()):JSONObject{
        fields.put("action",action).put("profile",profile.json())
        val response=bridge.request(fields)
        retryAfter=maxOf(retryAfter,response.optLong("retry_after",0))
        if(response.has("error"))throw PlaybackFailure(response.getString("error"))
        return response
    }
    private fun work(command:JSONObject):JSONObject {
        val result=request("download_work",JSONObject().put("command",command)).optJSONObject("value")?:JSONObject()
        if(result.optBoolean("stale"))throw PlaybackFailure("DOWNLOAD_STALE")
        if(result.has("error"))throw PlaybackFailure(result.getString("error"))
        return result
    }
    private fun command(action:String, job:JSONObject):JSONObject=JSONObject().put("action",action)
        .put("recording_id",job.getString("recording_id")).put("attempt",job.getString("attempt"))

    override fun doWork(): Result {
        if(!gate.tryLock())return Result.retry()
        try {
            val started=SystemClock.elapsedRealtime()
            profile=PlaybackProfile(canonicalUuid(inputData.getString("server")?:return Result.failure()),
                canonicalUuid(inputData.getString("account")?:return Result.failure()))
            files=DownloadFiles(applicationContext,profile)
            val actual=bridge.request(JSONObject().put("action","profile")).optJSONObject("value") ?: return Result.success()
            if(PlaybackProfile.fromJson(actual)!=profile)return Result.success()
            if(inputData.getBoolean("maintenance",false)) {
                work(JSONObject().put("action","reconcile").put("metered",network.isActiveNetworkMetered))
                repeat(12){
                    if(isStopped || PlaybackOwnership.current()!=profile)return Result.success()
                    val job=work(JSONObject().put("action","cleanup_claim")).optJSONObject("job")?:return Result.success()
                    work(command("removed",job))
                }
                return Result.success()
            }
            if(DownloadScheduler.MANUAL in tags && !isStopped)promote(notification.preparing())
            // The identical Rust core and credential gate also drive sync when
            // the Activity is absent. Only bounded pages run per work batch.
            for(i in 0 until 3){
                if(isStopped)return Result.retry()
                val status=try{request("background_sync").getJSONObject("value").optString("state")}catch(error:PlaybackFailure){
                    if(error.code in terminal)return Result.success()
                    if(retryAfter>0){DownloadScheduler.kick(applicationContext,profile,true,retryAfter);return Result.success()}
                    return Result.retry()
                }
                if(status!="syncing")break
            }
            work(JSONObject().put("action","reconcile").put("metered",network.isActiveNetworkMetered))
            val batch=DownloadBatch(started,SystemClock.elapsedRealtime())
            var checks=0
            while(batch.beginStep(SystemClock.elapsedRealtime())){
                if(isStopped || PlaybackOwnership.current()!=profile)return Result.success()
                val claim=work(JSONObject().put("action","claim").put("metered",network.isActiveNetworkMetered))
                val job=claim.optJSONObject("job")
                if(job==null){
                    if(checks>=8){
                        DownloadScheduler.kick(applicationContext,profile,true,15)
                        return Result.success()
                    }
                    val check=work(JSONObject().put("action","flac_check"))
                    if(check.has("recording_id")){
                        val reply=request("storage_grant",JSONObject().put("recording_id",check.getString("recording_id")))
                        val value=reply.optJSONObject("value")
                        if(value!=null && value.optBoolean("local_file")){
                            val asset=StorageAudioGrant.parse(value).asset
                            if(asset.mime=="audio/flac")check.put("target",asset.digest)
                        }
                        work(check.put("action","flac_checked"))
                        checks++
                        continue
                    }
                    if(!network.isActiveNetworkMetered)runCatching{cacheArtwork(batch.deadline)}
                    if(claim.optInt("pending")>0 && claim.optInt("waiting_wifi")==claim.optInt("pending")){
                        DownloadScheduler.waitForWifi(applicationContext,profile)
                        return Result.success()
                    }
                    if(claim.optInt("pending")>0)
                        DownloadScheduler.waitForStorage(applicationContext,profile,inputData.getBoolean("pending",false))
                    return Result.success()
                }
                try{
                    if(job.getString("state").startsWith("removing"))work(command("removed",job))
                    else copy(job,batch)
                }catch(error:PlaybackFailure){
                    if(error.code in terminal)return Result.success()
                    if(error.code=="DOWNLOAD_STALE")continue
                    if(error.code=="DOWNLOAD_WAITING_WIFI"){
                        runCatching{work(command("waiting_wifi",job))}
                        continue
                    }
                    if(error.code=="DOWNLOAD_PART_MISSING" || error.code=="DOWNLOAD_HASH_OR_FORMAT"){
                        runCatching {files.resetPart(job.getString("attempt"));work(command("reset",job))}
                    }
                    val retryable=error.code !in setOf("DOWNLOAD_HASH_OR_FORMAT","DOWNLOAD_NO_SPACE","STORAGE_AUDIO_INVALID","VALIDATION_FAILED","SYNC_CONFLICT","RECORDING_NOT_FOUND")
                    runCatching{work(command("failed",job).put("code",error.code).put("retryable",retryable))}
                    if(retryAfter>0){DownloadScheduler.kick(applicationContext,profile,true,retryAfter);return Result.success()}
                }catch(_:IOException){
                    runCatching{work(command("failed",job).put("code","STORAGE_UNAVAILABLE").put("retryable",true))}
                    return Result.retry()
                }
            }
            DownloadScheduler.kick(applicationContext,profile,true)
            return Result.success()
        }catch(error:PlaybackFailure){
            return if(error.code in terminal)Result.success()else Result.retry()
        }catch(_:Exception){return Result.retry()}
        finally{gate.unlock()}
    }

    private fun cacheArtwork(deadline:Long) {
        if(SystemClock.elapsedRealtime()>=deadline || network.isActiveNetworkMetered)return
        val claim=work(JSONObject().put("action","artwork_claim"))
        val release=claim.optString("release_id").takeIf{it.isNotBlank() && it!="null"}?:return
        val backgrounds=OfflineBackground(applicationContext,profile)
        if(files.artwork.has(release)&&backgrounds.read("release",release,true)!=null)return
        val reply=request("artwork_grant",JSONObject().put("release_id",release))
        val grant=reply.optJSONObject("value")?.let{StorageAudioGrant.parse(it,true)}?:return
        fun active()=!isStopped && PlaybackOwnership.current()==profile && !network.isActiveNetworkMetered && SystemClock.elapsedRealtime()<deadline
        if(!files.artwork.has(release))files.artwork.cache(release,grant){active()}
        // The PC owns generation. The phone pins only a ready object, after
        // a native lookup keyed by the original Storage object's digest.
        if(active())runCatching {
            if(backgrounds.read("release",release,true)==null){
                val reply=request("background_lookup",JSONObject().put("digest",grant.asset.digest).put("size",grant.asset.size))
                reply.optJSONObject("value")?.let{backgrounds.fetch("release",release,StorageAudioGrant.parse(it,true),true){active()}}
            }
        }
    }

    private fun grant(job:JSONObject):StorageAudioGrant? {
        val reply=request("storage_grant",JSONObject().put("recording_id",job.getString("recording_id")))
        return reply.optJSONObject("value")?.let(StorageAudioGrant::parse)
    }
    private fun acquireIfMissing(job:JSONObject):StorageAudioGrant? {
        val operation=job.optString("acquisition_operation").takeIf{it.isNotBlank()&&it!="null"}?:return null
        if(!job.optBoolean("acquisition_accepted")){
            val body=JSONObject().put("recording_id",job.getString("recording_id")).put("attempt",job.getString("attempt"))
                .put("metered",network.isActiveNetworkMetered)
            val response=request("acquire_sources",body).getJSONObject("value")
            work(command("acquisition_accepted",job).put("diagnostics",response))
        }else{
            // A status observation is separate from resubmitting an acquisition.
            val response=runCatching{request("acquisition_status",JSONObject().put("operation_id",operation)).getJSONObject("value")}.getOrNull()
            if(response!=null){
                work(command("acquisition_status",job).put("diagnostics",response))
                if(response.optJSONObject("job")?.optString("status") in setOf("failed","cancelled")){
                    // A provider can fail while another device publishes a verified copy.
                    grant(job)?.let { return it }
                    work(command("failed",job).put("code","STORAGE_ACQUISITION_FAILED").put("retryable",false))
                    throw PlaybackFailure("DOWNLOAD_STALE")
                }
            }
        }
        return null
    }
    private fun copy(job:JSONObject,batch:DownloadBatch){
        val deadline=batch.deadline
        if(network.isActiveNetworkMetered && !job.getBoolean("metered_ok"))throw PlaybackFailure("DOWNLOAD_WAITING_WIFI")
        var ticket=grant(job) ?: acquireIfMissing(job) ?: run { work(command("waiting",job));return }
        val result=work(command("prepare",job).put("digest",ticket.asset.digest)
            .put("size",ticket.asset.size).put("mime",ticket.asset.mime).put("duration",ticket.duration?:JSONObject.NULL))
        if(result.optBoolean("done"))return
        val prepared=result.getJSONObject("job")
        var offset=prepared.getLong("bytes")
        if(files.reusable(prepared)){
            work(command("progress",prepared).put("bytes",ticket.asset.size))
            work(command("complete",prepared))
            runCatching{cacheArtwork(deadline)}
            return
        }
        if(offset==ticket.asset.size){work(command("complete",prepared));runCatching{cacheArtwork(deadline)};return}
        val attempt=prepared.getString("attempt")
        showProgress(batch,attempt,offset,ticket.asset.size)
        for(retry in 0..1){
            if(isStopped || PlaybackOwnership.current()!=profile)throw PlaybackFailure("AUTH_SESSION_EXPIRED")
            try{
                val range=AudioRange.resolve(ticket.asset.size,offset,minOf(CHUNK,ticket.asset.size-offset))
                val buffer=ByteArray(range.length.toInt())
                StorageAudioTransport.open(ticket,range).use{input->
                    var read=0
                    while(read<buffer.size){
                        if(isStopped || PlaybackOwnership.current()!=profile)throw PlaybackFailure("AUTH_SESSION_EXPIRED")
                        if(network.isActiveNetworkMetered && !job.getBoolean("metered_ok"))throw PlaybackFailure("DOWNLOAD_WAITING_WIFI")
                        if(SystemClock.elapsedRealtime()>=batch.transferDeadline)return
                        val count=input.read(buffer,read,minOf(64*1024,buffer.size-read))
                        if(count<=0)throw IOException("STORAGE_AUDIO_TRUNCATED")
                        read+=count
                        if(read<buffer.size)showProgress(batch,attempt,offset+read,ticket.asset.size)
                    }
                }
                // Crash tail is repaired at next offset. The state commit is
                // conditional on the same queued attempt and profile.
                files.append(attempt,offset,buffer,offset==0L)
                offset+=range.length
                work(command("progress",prepared).put("bytes",offset))
                batch.committedChunk()
                if(offset==ticket.asset.size)work(command("complete",prepared))
                showProgress(batch,attempt,offset,ticket.asset.size)
                if(offset==ticket.asset.size)runCatching{cacheArtwork(deadline)}
                return
            }catch(error:PlaybackFailure){
                if(error.code!="STORAGE_TICKET_REJECTED" || retry==1)throw error
                val refreshed=grant(job)?:throw PlaybackFailure("STORAGE_UNAVAILABLE")
                if(refreshed.asset!=ticket.asset)throw PlaybackFailure("STORAGE_AUDIO_CHANGED")
                ticket=refreshed
            }
        }
    }
    companion object {
        private val gate=ReentrantLock()
        private const val CHUNK=1024L*1024
        private val terminal=setOf("AUTH_SESSION_EXPIRED","AUTH_SESSION_REVOKED","AUTH_FORBIDDEN","ACCOUNT_BLOCKED")
    }
}
