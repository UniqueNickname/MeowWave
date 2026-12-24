package app.meowwave.client

import android.content.Context
import android.util.AtomicFile
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

/** Only already-published, scoped Storage sidecars; no provider lookup or
 * acquisition. Verified bytes and per-device offset stay app-private. */
internal class OfflineLyrics(context:Context,private val profile:PlaybackProfile) {
    private val dir=File(File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account),"lyrics")
    private fun file(recording:String)=File(dir,canonicalUuid(recording)+".json")
    private fun offsetFile(recording:String)=File(dir,canonicalUuid(recording)+".offset")
    private fun digest(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02x".format(it.toInt() and 0xff)}
    private fun offset(recording:String)=runCatching{offsetFile(recording).inputStream().use{readBounded(it,16)}.toString(Charsets.UTF_8).toInt().coerceIn(-10000,10000)}.getOrDefault(0)
    fun setOffset(recording:String,value:Int):JSONObject {
        require(value in -10000..10000)
        PlaybackOwnership.whileOwned(profile){
            check(dir.isDirectory || dir.mkdirs());val atomic=AtomicFile(offsetFile(recording));val out=atomic.startWrite()
            try{out.write(value.toString().toByteArray());atomic.finishWrite(out)}catch(error:Exception){atomic.failWrite(out);throw error}
        }
        return JSONObject().put("offset_ms",value)
    }
    private fun decode(recording:String,bytes:ByteArray,expected:String):JSONObject {
        require(bytes.size in 1..LIMIT && digest(bytes)==expected)
        val stored=JSONObject(bytes.toString(Charsets.UTF_8))
        require(stored.getString("recording_id")==recording && stored.getString("provider")=="lrclib")
        val format=stored.getString("format");require(format in setOf("plain","lrc"))
        val original=JSONObject(stored.getString("original"))
        val content=original.optString(if(format=="lrc")"syncedLyrics" else "plainLyrics","")
        require(content.isNotBlank() && content!="null" && content.length<=LIMIT)
        return JSONObject().put("format",format).put("text",content).put("plain",original.optString("plainLyrics","").takeIf{it.isNotBlank()&&it!="null"&&it.length<=LIMIT}?:JSONObject.NULL).put("offset_ms",offset(recording))
    }
    fun read(recording:String):JSONObject?=PlaybackOwnership.whileOwned(profile){
        runCatching{
            val source=AtomicFile(file(recording)).openRead().use{readBounded(it,LIMIT+128)}
            require(source.size>65 && source[64]=='\n'.code.toByte())
            val expected=source.copyOfRange(0,64).toString(Charsets.US_ASCII)
            require(expected.matches(Regex("[0-9a-f]{64}")))
            decode(recording,source.copyOfRange(65,source.size),expected).put("cached",true)
        }.getOrNull()
    }
    fun fetch(recording:String,grant:StorageAudioGrant):JSONObject {
        require(grant.asset.size in 1..LIMIT.toLong() && grant.asset.mime=="application/json")
        val bytes=ByteArray(grant.asset.size.toInt())
        StorageAudioTransport.open(grant,AudioRange.resolve(grant.asset.size,0,-1)).use{stream->
            var read=0
            while(read<bytes.size){
                if(PlaybackOwnership.current()!=profile)throw PlaybackFailure("AUTH_SESSION_EXPIRED")
                val count=stream.read(bytes,read,minOf(65536,bytes.size-read));require(count>0);read+=count
            }
        }
        val result=decode(recording,bytes,grant.asset.digest).put("cached",false)
        PlaybackOwnership.whileOwned(profile){
            check(dir.isDirectory || dir.mkdirs())
            val candidates=dir.listFiles()?.filter{it.isFile&&it.name.endsWith(".json")&&it.name!=file(recording).name}?.sortedBy{it.lastModified()}?:emptyList()
            var used=candidates.sumOf{it.length()};var count=candidates.size
            for(old in candidates){if(used+bytes.size+65<=16L*1024*1024 && count<128)break;val size=old.length();if(old.delete()){used-=size;count--}}
            if(used+bytes.size+65<=16L*1024*1024 && count<128){
                val atomic=AtomicFile(file(recording));val out=atomic.startWrite()
                try{out.write((grant.asset.digest+"\n").toByteArray(Charsets.US_ASCII));out.write(bytes);atomic.finishWrite(out)}catch(error:Exception){atomic.failWrite(out);throw error}
            }
        }
        return result
    }
    companion object{private const val LIMIT=2*1024*1024}
}
