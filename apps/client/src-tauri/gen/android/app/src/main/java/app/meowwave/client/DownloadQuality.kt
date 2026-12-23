package app.meowwave.client

import android.media.MediaExtractor
import android.media.MediaFormat
import java.io.File
import java.io.RandomAccessFile

/** Only measured properties count: unknown formats, equal or uncertain
 * changes, and channel/sample-rate regressions never replace a ready file. */
internal data class DownloadQuality(val codec:String, val sampleRate:Int, val channels:Int,
                                    val bitDepth:Int?, val bitrate:Int?, val durationMs:Long?=null) {
    private val lossless get()=codec in setOf("flac","alac","pcm")
    private fun tier():Int? {
        val bits=bitrate ?:return null
        val thresholds=when(codec){
            "mp3" -> listOf(256000 to 6,192000 to 5,160000 to 3,128000 to 2,96000 to 1,64000 to 0)
            "aac" -> listOf(192000 to 6,160000 to 5,128000 to 4,96000 to 3)
            "opus" -> listOf(128000 to 6,96000 to 4)
            "vorbis" -> listOf(320000 to 6,160000 to 5)
            else -> return null
        }
        return thresholds.firstOrNull{bits>=it.first}?.second?.plus(1)?:0
    }

    fun improves(old:DownloadQuality):Boolean {
        if(channels<=0 || old.channels<=0 || channels!=old.channels || sampleRate<=0 ||
            old.sampleRate<=0 || sampleRate<old.sampleRate)return false
        if(durationMs!=null && old.durationMs!=null && kotlin.math.abs(durationMs-old.durationMs)>5000)return false
        if(lossless && !old.lossless)return old.codec in setOf("mp3","aac","opus","vorbis")
        if(old.lossless && !lossless)return false
        if(old.lossless && lossless){
            val oldDepth=old.bitDepth?:return false
            val depth=bitDepth?:return false
            return depth>=oldDepth && (depth>oldDepth || sampleRate>old.sampleRate)
        }
        val before=old.tier()?:return false
        val after=tier()?:return false
        return after>before || (codec==old.codec && (bitrate?:0)>(old.bitrate?:0))
    }

    companion object {
        private fun positive(format:MediaFormat,key:String):Int?=
            runCatching{format.getInteger(key)}.getOrNull()?.takeIf{it>0}

        /** FLAC STREAMINFO is authoritative for bit depth; WAV PCM uses its
         * bounded fmt chunk, not an assumed decoder output format. */
        private fun depth(file:File,codec:String):Int?=runCatching {
            RandomAccessFile(file,"r").use { fd ->
                when(codec){
                    "flac" -> {
                        if(fd.readInt()!=0x664c6143 || (fd.readInt() and 0x7fffffff) !=34)return@use null
                        fd.seek(18);((fd.readLong() ushr 36).toInt() and 31)+1
                    }
                    "pcm" -> {
                        if(fd.readInt()!=0x52494646)return@use null
                        fd.skipBytes(4)
                        if(fd.readInt()!=0x57415645)return@use null
                        while(fd.filePointer+8<=minOf(fd.length(),65536L)){
                            val type=fd.readInt()
                            val size=Integer.reverseBytes(fd.readInt()).toLong() and 0xffffffffL
                            val start=fd.filePointer
                            if(size>fd.length()-start)return@use null
                            if(type==0x666d7420 && size>=16){
                                val encoding=java.lang.Short.reverseBytes(fd.readShort()).toInt() and 0xffff
                                if(encoding !in setOf(1,3))return@use null
                                fd.seek(start+14)
                                return@use (java.lang.Short.reverseBytes(fd.readShort()).toInt() and 0xffff).takeIf{it in 1..64}
                            }
                            fd.seek(start+size+(size and 1L))
                        }
                        null
                    }
                    else -> null
                }
            }
        }.getOrNull()

        fun measure(file:File):DownloadQuality?=runCatching {
            val extractor=MediaExtractor()
            try {
                extractor.setDataSource(file.absolutePath)
                for(i in 0 until extractor.trackCount){
                    val f=extractor.getTrackFormat(i)
                    val codec=when(f.getString(MediaFormat.KEY_MIME)){
                        "audio/flac" -> "flac"
                        "audio/raw" -> "pcm"
                        "audio/alac" -> "alac"
                        "audio/mpeg" -> "mp3"
                        "audio/mp4a-latm","audio/aac" -> "aac"
                        "audio/opus" -> "opus"
                        "audio/vorbis" -> "vorbis"
                        else -> continue
                    }
                    return@runCatching DownloadQuality(codec,positive(f,MediaFormat.KEY_SAMPLE_RATE)?:0,
                        positive(f,MediaFormat.KEY_CHANNEL_COUNT)?:0,depth(file,codec),positive(f,MediaFormat.KEY_BIT_RATE),
                        runCatching{f.getLong(MediaFormat.KEY_DURATION)/1000}.getOrNull()?.takeIf{it>0})
                }
                null
            }finally{extractor.release()}
        }.getOrNull()
    }
}
