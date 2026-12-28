package app.meowwave.client

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.MediaMetadataRetriever
import android.util.AtomicFile
import android.util.Base64
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.MessageDigest

/** Verify the Storage object before decoding a bounded private thumbnail.
 * The original background upscale pipeline is never invoked on Android. */
internal class OfflineArtwork(private val context:Context,private val profile:PlaybackProfile){
    private val dir=File(File(File(File(context.noBackupFilesDir,"profiles"),canonicalUuid(profile.server)),canonicalUuid(profile.account)),"artwork-thumbs")
    private fun file(release:String)=File(dir,canonicalUuid(release)+".jpg")
    fun has(release:String)=file(release).let{it.isFile && it.length() in 1..MAX_THUMB.toLong()}
    private fun catalogFile(id:String)=File(dir,"catalog-"+canonicalUuid(id)+".jpg")
    fun dataUrl(release:String):String?=try{
        val src=if(has(release))file(release) else catalogFile(release).takeIf {
            it.isFile && System.currentTimeMillis()-it.lastModified() in 0..3600000L
        }
        src?.let{"data:image/jpeg;base64,"+Base64.encodeToString(it.inputStream().use{input->readBounded(input,MAX_THUMB)},Base64.NO_WRAP)}
    }catch(_:Exception){null}

    fun cache(release:String,grant:StorageAudioGrant,keepGoing:()->Boolean){
        require(grant.asset.size in 1..8L*1024*1024)
        val data=ByteArray(grant.asset.size.toInt())
        StorageAudioTransport.open(grant,AudioRange.resolve(grant.asset.size,0,-1)).use{stream->
            var bytes=0
            while(bytes<data.size){
                if(!keepGoing())throw PlaybackFailure("AUTH_SESSION_EXPIRED")
                val count=stream.read(data,bytes,minOf(65536,data.size-bytes))
                if(count<=0)throw PlaybackFailure("STORAGE_AUDIO_INVALID")
                bytes+=count
            }
        }
        val digest=MessageDigest.getInstance("SHA-256").digest(data).joinToString(""){ "%02x".format(it.toInt() and 0xff) }
        if(digest!=grant.asset.digest)throw PlaybackFailure("STORAGE_AUDIO_INVALID")
        save(release, data)
    }

    fun embedded(recording:String, release:String?):String? = runCatching {
        val key=release ?: recording
        val audio=VerifiedLocalAudio(context).find(PlaybackAddress(profile,recording,recording)) ?: return null
        val reader=MediaMetadataRetriever()
        val data=try {
            reader.setDataSource(audio.file.absolutePath)
            reader.embeddedPicture
        } finally { reader.release() }
        if(data==null || data.size !in 1..8*1024*1024)return null
        save(key,data)
        dataUrl(key)
    }.getOrNull()

    fun remember(id:String,image:String){
        val prefix="data:image/jpeg;base64,"
        require(image.startsWith(prefix) && image.length<360000)
        save(id,Base64.decode(image.substring(prefix.length),Base64.NO_WRAP),true)
    }

    private fun save(release:String, data:ByteArray, temporary:Boolean=false){
        val opts=BitmapFactory.Options().apply{inJustDecodeBounds=true}
        BitmapFactory.decodeByteArray(data,0,data.size,opts)
        require(opts.outWidth in 1..4096 && opts.outHeight in 1..4096)
        var sample=1
        while(maxOf(opts.outWidth,opts.outHeight)/sample>192)sample*=2
        val bitmap=BitmapFactory.decodeByteArray(data,0,data.size,BitmapFactory.Options().apply{inSampleSize=sample})?:error("invalid artwork")
        val thumb=try {
            val result=ByteArrayOutputStream()
            check(bitmap.compress(Bitmap.CompressFormat.JPEG,75,result))
            result.toByteArray().also{require(it.size<=MAX_THUMB)}
        }finally{bitmap.recycle()}
        PlaybackOwnership.whileOwned(profile){
            check(dir.isDirectory || dir.mkdirs())
            val cached=dir.listFiles()?.filter{it.isFile && it.name.endsWith(".jpg") && it.name!=file(release).name}?.sortedBy{it.lastModified()}?:emptyList()
            var used=cached.sumOf{it.length()}
            for(old in cached){
                if(used+thumb.size<=96L*1024*1024)break
                val length=old.length()
                if(old.delete())used-=length
            }
            if(used+thumb.size>96L*1024*1024)return@whileOwned
            val atomic=AtomicFile(if(temporary)catalogFile(release) else file(release))
            val output=atomic.startWrite()
            try{output.write(thumb);atomic.finishWrite(output)}
            catch(error:Exception){atomic.failWrite(output);throw error}
        }
    }
    companion object {private const val MAX_THUMB=64*1024}
}
