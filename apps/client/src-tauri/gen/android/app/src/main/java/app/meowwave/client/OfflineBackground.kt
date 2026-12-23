package app.meowwave.client

import android.content.Context
import android.graphics.BitmapFactory
import android.util.AtomicFile
import android.util.Base64
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

/** Separate bounded cache of verified large Storage objects. Never returns an
 * original/thumbnail for the background, and never computes an upscale. */
internal class OfflineBackground(context:Context,private val profile:PlaybackProfile) {
    private val dir=File(File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account),"background-artwork")
    private fun path(kind:String,id:String,pin:Boolean):File {
        require(kind in setOf("release","artist","recording"))
        return File(File(dir,if(pin)"pinned" else "cache"),"$kind-${canonicalUuid(id)}.cache")
    }
    private fun digest(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02x".format(it.toInt() and 0xff)}
    private fun verified(bytes:ByteArray,expected:String):Boolean {
        if(bytes.size !in 1..LIMIT || digest(bytes)!=expected)return false
        val bounds=BitmapFactory.Options().apply{inJustDecodeBounds=true}
        BitmapFactory.decodeByteArray(bytes,0,bytes.size,bounds)
        return bounds.outMimeType=="image/webp" && bounds.outWidth in 1..4096 && bounds.outHeight in 1..4096
    }
    fun read(kind:String,id:String,pinnedOnly:Boolean=false):JSONObject?=PlaybackOwnership.whileOwned(profile){
        for(pin in if(pinnedOnly)listOf(true)else listOf(true,false)){
            val file=path(kind,id,pin)
            val cached=runCatching{
                val bytes=AtomicFile(file).openRead().use{readBounded(it,LIMIT+65)}
                require(bytes.size>65 && bytes[64]=='\n'.code.toByte())
                val original=bytes.copyOfRange(65,bytes.size)
                require(verified(original,bytes.copyOfRange(0,64).toString(Charsets.US_ASCII)))
                file.setLastModified(System.currentTimeMillis())
                JSONObject().put("artwork","data:image/webp;base64,"+Base64.encodeToString(original,Base64.NO_WRAP))
            }.getOrNull()
            if(cached!=null)return@whileOwned cached
        }
        null
    }
    fun fetch(kind:String,id:String,grant:StorageAudioGrant,pin:Boolean,keepGoing:()->Boolean={true}):JSONObject? {
        require(grant.asset.mime=="image/webp" && grant.asset.size in 1..LIMIT.toLong())
        val data=ByteArray(grant.asset.size.toInt())
        StorageAudioTransport.open(grant,AudioRange.resolve(grant.asset.size,0,-1)).use{stream->
            var bytes=0
            while(bytes<data.size){
                if(!keepGoing()||PlaybackOwnership.current()!=profile)throw PlaybackFailure("AUTH_SESSION_EXPIRED")
                val count=stream.read(data,bytes,minOf(65536,data.size-bytes));require(count>0);bytes+=count
            }
        }
        require(verified(data,grant.asset.digest))
        PlaybackOwnership.whileOwned(profile){
            val file=path(kind,id,pin);val folder=checkNotNull(file.parentFile);check(folder.isDirectory||folder.mkdirs())
            val quota=if(pin)512L*1024*1024 else 96L*1024*1024
            val candidates=folder.listFiles()?.filter{it.isFile&&it.name.endsWith(".cache")&&it!=file}?.sortedBy{it.lastModified()}?:emptyList()
            var used=candidates.sumOf{it.length()}
            for(old in candidates){if(used+data.size+65<=quota)break;val size=old.length();if(old.delete())used-=size}
            if(used+data.size+65<=quota){
                val atomic=AtomicFile(file);val out=atomic.startWrite()
                try{out.write((grant.asset.digest+"\n").toByteArray(Charsets.US_ASCII));out.write(data);atomic.finishWrite(out)}catch(error:Exception){atomic.failWrite(out);throw error}
            }
        }
        return JSONObject().put("artwork","data:image/webp;base64,"+Base64.encodeToString(data,Base64.NO_WRAP))
    }
    companion object{private const val LIMIT=8*1024*1024}
}
