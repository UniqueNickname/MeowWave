package app.meowwave.client

import android.content.Context
import android.media.MediaExtractor
import android.media.MediaFormat
import android.system.Os
import android.system.OsConstants
import android.util.AtomicFile
import org.json.JSONObject
import java.io.File
import java.io.RandomAccessFile
import java.security.MessageDigest
import kotlin.math.abs

/** Process-wide read lease, including the foreground MediaSession loader.
 * No object is replaced or deleted while a player owns an open descriptor. */
internal object AudioFileLeases {
    private val counts=mutableMapOf<String,Int>()
    @Synchronized fun acquire(file: File): AutoCloseable {
        val key=file.canonicalPath
        counts[key]=(counts[key]?:0)+1
        var released=false
        return AutoCloseable { synchronized(this) {
            if(!released) {
                released=true
                val count=(counts[key]?:1)-1
                if(count<=0)counts.remove(key) else counts[key]=count
            }
        } }
    }
    @Synchronized fun withoutLease(file: File, action: () -> Unit): Boolean {
        if((counts[file.canonicalPath]?:0)>0)return false
        action()
        return true
    }
}

internal class DownloadFiles(private val context: Context, private val profile: PlaybackProfile) {
    val artwork=OfflineArtwork(context,profile)
    private val root=File(File(File(File(context.noBackupFilesDir,"profiles"),canonicalUuid(profile.server)),canonicalUuid(profile.account)),"audio")
    private val parts=File(root,"parts")
    private val objects=File(root,"objects")
    private val ready=File(root,"ready")
    private fun objectFile(digest: String): File {
        require(digest.matches(Regex("[0-9a-f]{64}")))
        return File(objects,digest)
    }
    private fun descriptor(recording: String) = File(ready,canonicalUuid(recording)+".json")
    private fun part(attempt: String)=File(parts,canonicalUuid(attempt)+".part")
    private fun ensure(dir: File) { check(dir.isDirectory || dir.mkdirs());check(dir.canonicalFile==File(root.canonicalFile,dir.name)) }
    fun usable(): Long = context.noBackupFilesDir.usableSpace
    fun readyObjectBytes(digest: String): Long = objectFile(digest).let {if(it.isFile)it.length() else 0L}
    fun hasReady(id: String,row: JSONObject): Boolean {
        val value=VerifiedLocalAudio(context).find(PlaybackAddress(profile,id,id))?:return false
        return value.asset.digest==row.optString("digest") && value.asset.size==row.optLong("size") && value.asset.mime==row.optString("mime")
    }

    /** Reconcile the part after a crash. Only SQLite's committed offset is
     * authoritative; a trailing fsynced chunk without a receipt is discarded. */
    fun append(attempt: String, offset: Long, data: ByteArray, reset: Boolean) {
        PlaybackOwnership.whileOwned(profile) {
            ensure(parts)
            val file=part(attempt)
            check(file.canonicalFile==File(parts.canonicalFile,file.name))
            RandomAccessFile(file,"rw").use { stream ->
                if(reset)stream.setLength(0)
                if(stream.length()<offset)throw PlaybackFailure("DOWNLOAD_PART_MISSING")
                if(stream.length()>offset)stream.setLength(offset)
                if(usable()<DownloadStore.RESERVE+data.size)throw PlaybackFailure("DOWNLOAD_NO_SPACE")
                stream.seek(offset)
                stream.write(data)
                stream.fd.sync()
            }
        }
    }

    private fun digest(file: RandomAccessFile): String {
        file.seek(0)
        val hash=MessageDigest.getInstance("SHA-256")
        val bytes=ByteArray(64*1024)
        while(true){val count=file.read(bytes);if(count<0)break; hash.update(bytes,0,count)}
        return hash.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) }
    }

    private fun matchesContainer(fd: RandomAccessFile,mime: String): Boolean {
        fd.seek(0)
        val head=ByteArray(12)
        val count=fd.read(head)
        if(count<4)return false
        fun ascii(start:Int,n:Int)=head.copyOfRange(start,start+n).toString(Charsets.US_ASCII)
        val sync=(head[0].toInt() and 255)==255 && (head[1].toInt() and 224)==224
        return when(mime){
            "audio/flac" -> ascii(0,4)=="fLaC"
            "audio/wav" -> count>=12 && ascii(0,4)=="RIFF" && ascii(8,4)=="WAVE"
            "audio/mp4" -> count>=8 && ascii(4,4)=="ftyp"
            "audio/mpeg" -> ascii(0,3)=="ID3" || sync
            "audio/aac" -> sync
            "audio/ogg" -> ascii(0,4)=="OggS"
            else -> false
        }
    }

    private fun verify(file: File,row: JSONObject): Boolean {
        return try {
            RandomAccessFile(file,"r").use { fd ->
                if(fd.length()!=row.getLong("size") || digest(fd)!=row.getString("digest") || !matchesContainer(fd,row.getString("mime"))) return false
                val extractor=MediaExtractor()
                try {
                    extractor.setDataSource(fd.fd)
                    var audio=false
                    var duration=0L
                    for(i in 0 until extractor.trackCount){
                        val format=extractor.getTrackFormat(i)
                        val codec=format.getString(MediaFormat.KEY_MIME)
                        val valid=when(row.getString("mime")){
                            "audio/flac" -> codec=="audio/flac"
                            "audio/mpeg" -> codec=="audio/mpeg"
                            "audio/wav" -> codec=="audio/raw"
                            "audio/mp4" -> codec in setOf("audio/mp4a-latm","audio/alac")
                            "audio/aac" -> codec in setOf("audio/mp4a-latm","audio/aac")
                            "audio/ogg" -> codec in setOf("audio/vorbis","audio/opus")
                            else -> false
                        }
                        if(valid){
                            audio=true
                            if(format.containsKey(MediaFormat.KEY_DURATION))duration=maxOf(duration,format.getLong(MediaFormat.KEY_DURATION)/1000)
                        }
                    }
                    val expected=row.optLong("duration",0)
                    audio && duration>0 && (expected<=0 || abs(expected-duration)<=5000)
                } finally { extractor.release() }
            }
        } catch (_:Exception){false}
    }

    private fun syncDirectory(dir: File) {
        val fd=Os.open(dir.absolutePath,OsConstants.O_RDONLY,0)
        try {Os.fsync(fd)} finally {Os.close(fd)}
    }

    /** The object is complete, hash + container + audio track verified, then
     * published by atomic rename; only afterwards is the ready descriptor
     * committed. A crash before DB complete can repeat this idempotently. */
    fun publish(row: JSONObject) {
        val attempt=row.getString("attempt")
        val id=row.getString("recording_id")
        val digest=row.getString("digest")
        val target=objectFile(digest)
        val staging=part(attempt)
        val existing=target.isFile && verify(target,row)
        if(!existing && !verify(staging,row))throw PlaybackFailure("DOWNLOAD_HASH_OR_FORMAT")
        PlaybackOwnership.whileOwned(profile) {
            ensure(objects);ensure(ready)
            if(!existing){
                if(!AudioFileLeases.withoutLease(target){
                    Os.rename(staging.absolutePath,target.absolutePath)
                    syncDirectory(objects)
                })throw PlaybackFailure("DOWNLOAD_IN_USE")
            } else if(staging.exists()) check(staging.delete())
            val manifest=JSONObject().put("version",1).put("recording_id",id).put("object_key",digest)
                .put("size_bytes",row.getLong("size")).put("mime_type",row.getString("mime"))
            val atomic=AtomicFile(descriptor(id))
            val output=atomic.startWrite()
            try {output.write(manifest.toString().toByteArray(Charsets.UTF_8));atomic.finishWrite(output)}
            catch(error:Exception){atomic.failWrite(output);throw error}
            check(atomic.openRead().use { JSONObject(readBounded(it,4096).toString(Charsets.UTF_8)).getString("object_key") }==digest)
            syncDirectory(ready)
        }
    }

    /** Stage candidate separately and hold the old object lease until the
     * verified strictly better replacement is published. A crash between
     * manifest and DB commit leaves both objects for recovery. */
    fun publishUpgrade(old:JSONObject, candidate:JSONObject, imported:Boolean=false):Boolean {
        val oldFile=objectFile(old.getString("digest"))
        val candidateFile=objectFile(candidate.getString("digest"))
        val staging=part(candidate.getString("attempt"))
        val id=candidate.getString("recording_id")
        if(hasReady(id,candidate)){
            // Only verified publication can put this candidate in ready.
            // Recover a committed manifest even if the retired old disk
            // object has since become unreadable.
            if(!verify(candidateFile,candidate))throw PlaybackFailure("DOWNLOAD_HASH_OR_FORMAT")
            return true
        }
        val current=if(verify(candidateFile,candidate))candidateFile else staging
        if(!hasReady(id,old) || !verify(current,candidate) || !verify(oldFile,old))
            throw PlaybackFailure("DOWNLOAD_HASH_OR_FORMAT")
        val before=DownloadQuality.measure(oldFile) ?:return false
        val after=DownloadQuality.measure(current) ?:return false
        if(imported){
            if(after.codec!="flac" || before.codec=="flac")return false
            if(before.durationMs!=null && after.durationMs!=null && kotlin.math.abs(before.durationMs-after.durationMs)>5000)return false
        }else if(!after.improves(before))return false
        PlaybackOwnership.whileOwned(profile){
            if(!AudioFileLeases.withoutLease(oldFile){
                publish(candidate)
            })throw PlaybackFailure("DOWNLOAD_IN_USE")
        }
        return true
    }

    /** Retired immutable objects may be deleted only after a committed DB
     * replacement and after checking every ready reference and read lease. */
    fun discardRetired(digest:String):Boolean=PlaybackOwnership.whileOwned(profile){
        val obj=objectFile(digest)
        AudioFileLeases.withoutLease(obj){
            val shared=ready.listFiles()?.any { candidate ->
                if(!candidate.isFile)return@any false
                try {candidate.inputStream().use {JSONObject(readBounded(it,4096).toString(Charsets.UTF_8)).getString("object_key")==digest}}
                catch(_:Exception){true}
            }?:false
            if(!shared && obj.exists()){check(obj.delete());syncDirectory(objects)}
        }
    }

    /** Existing immutable object can be published for a second recording; no
     * second transfer or extra quota is required. */
    fun reusable(row: JSONObject)=objectFile(row.getString("digest")).let { it.isFile && verify(it,row) }
    fun resetPart(attempt:String){PlaybackOwnership.whileOwned(profile){val f=part(attempt);if(f.exists())check(f.delete())}}
    fun cleanParts(active: Set<String>) {
        if(!parts.isDirectory)return
        PlaybackOwnership.whileOwned(profile){
            parts.listFiles()?.filter { it.isFile && it.name.endsWith(".part") && it.name.removeSuffix(".part") !in active }?.forEach {file ->
                if(file.canonicalFile==File(parts.canonicalFile,file.name))file.delete()
            }
        }
    }

    /** Canonical redirect reuses the already verified bytes. Never move an
     * active player descriptor, and never overwrite a different ready asset. */
    fun rebind(old: String, canonical: String, row: JSONObject): Boolean = PlaybackOwnership.whileOwned(profile) {
        if (!hasReady(old,row)) return@whileOwned false
        val digest=row.getString("digest")
        val existing=descriptor(canonical)
        if(existing.isFile) {
            val value=runCatching{existing.inputStream().use{JSONObject(readBounded(it,4096).toString(Charsets.UTF_8))}}.getOrNull()
            if(value?.optString("object_key")!=digest)return@whileOwned false
        }
        AudioFileLeases.withoutLease(objectFile(digest)){
            ensure(ready)
            val manifest=JSONObject().put("version",1).put("recording_id",canonical).put("object_key",digest)
                .put("size_bytes",row.getLong("size")).put("mime_type",row.getString("mime"))
            val atomic=AtomicFile(existing)
            val output=atomic.startWrite()
            try {output.write(manifest.toString().toByteArray(Charsets.UTF_8));atomic.finishWrite(output)}
            catch(error:Exception){atomic.failWrite(output);throw error}
            check(descriptor(old).delete() || !descriptor(old).exists())
            syncDirectory(ready)
        }
    }

    /** Removal is only a local reference. Other recordings sharing the same
     * digest and open playback leases protect the immutable object. */
    fun remove(recording: String, digest: String?): Boolean = PlaybackOwnership.whileOwned(profile) {
        val path=descriptor(recording)
        if(digest.isNullOrBlank()) {
            if(path.exists())check(path.delete())
            return@whileOwned true
        }
        val obj=objectFile(digest)
        AudioFileLeases.withoutLease(obj){
            if(path.exists())check(path.delete())
            if(ready.isDirectory)syncDirectory(ready)
            val shared=ready.listFiles()?.any { candidate ->
                if(!candidate.isFile)return@any false
                try {candidate.inputStream().use {JSONObject(readBounded(it,4096).toString(Charsets.UTF_8)).getString("object_key")==digest}}
                catch(_:Exception){ true } // Unknown descriptor: preserve bytes.
            }?:false
            if(!shared && obj.exists()){check(obj.delete());syncDirectory(objects)}
        }
    }
}
