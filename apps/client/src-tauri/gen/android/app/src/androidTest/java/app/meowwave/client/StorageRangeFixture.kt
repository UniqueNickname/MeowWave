package app.meowwave.client

import android.content.Context
import org.json.JSONObject
import java.net.InetAddress
import java.security.KeyStore
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.KeyManagerFactory
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLServerSocket
import javax.net.ssl.TrustManagerFactory

/** Only the Android test APK holds this self-signed loopback key. The
 * production transport still uses platform TLS verification/hostname checks;
 * tests scope the temporary trust anchor to this process and restore it. */
internal class StorageRangeFixture(context:Context, private val data:ByteArray,
                                   private val digest:String, private val first:Int,
                                   private val mime:String="audio/wav", private val kind:String="audio",
                                   private val full:Boolean=false):AutoCloseable {
    private val password="fixture-only".toCharArray()
    private val keys=KeyStore.getInstance("PKCS12").apply{
        context.assets.open("storage-loopback-test.p12").use{load(it,password)}
    }
    private val serverContext=SSLContext.getInstance("TLS").apply{
        val km=KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply{init(keys,password)}
        init(km.keyManagers,null,null)
    }
    private val clientContext=SSLContext.getInstance("TLS").apply{
        val roots=KeyStore.getInstance(KeyStore.getDefaultType()).apply{
            load(null,null);setCertificateEntry("test-loopback",keys.getCertificate("test"))
        }
        val tm=TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply{init(roots)}
        init(null,tm.trustManagers,null)
    }
    private val listener=(serverContext.serverSocketFactory.createServerSocket(0,4,InetAddress.getByName("127.0.0.1")) as SSLServerSocket)
        .apply{soTimeout=20_000}
    private val original=HttpsURLConnection.getDefaultSSLSocketFactory()
    val ticket="mw-storage-v1.Zml4dHVyZQ."+"A".repeat(86)
    val grant=StorageAudioGrant.parse(JSONObject().put("object_key",digest).put("size_bytes",data.size)
        .put("mime_type",mime).put("duration_ms",if(kind=="audio")2000 else JSONObject.NULL)
        .put("url","https://127.0.0.1:${listener.localPort}/v1/objects/$kind/$digest").put("ticket",ticket),artwork=kind=="artwork",lyrics=kind=="lyrics")
    private val executor=Executors.newSingleThreadExecutor()
    private val served=executor.submit {
        for(index in if(full)0..0 else 0..3){
            listener.accept().use{socket->
                socket.soTimeout=15_000
                val input=socket.getInputStream().bufferedReader(Charsets.US_ASCII)
                check(input.readLine()=="GET /v1/objects/$kind/$digest HTTP/1.1")
                val headers=mutableMapOf<String,String>()
                while(true){
                    val line=input.readLine()?:error("request closed")
                    if(line.isEmpty())break
                    val colon=line.indexOf(':');check(colon>0)
                    headers[line.substring(0,colon).lowercase()]=line.substring(colon+1).trim()
                }
                check(headers["authorization"]=="Bearer $ticket")
                check(headers["accept-encoding"]=="identity")
                if(full){
                    check(headers["range"]==null)
                    val output=socket.getOutputStream()
                    output.write(("HTTP/1.1 200 OK\r\nContent-Type: $mime\r\nContent-Length: ${data.size}\r\nETag: \"$digest\"\r\nConnection: close\r\n\r\n").toByteArray(Charsets.US_ASCII))
                    output.write(data);output.flush()
                    return@use
                }
                val start=if(index<2)0 else first
                val end=if(index<2)first-1 else data.lastIndex
                check(headers["range"]=="bytes=$start-$end")
                val etag=if(index==2)"0".repeat(64)else digest
                val output=socket.getOutputStream()
                output.write(("HTTP/1.1 206 Partial Content\r\n"+
                    "Content-Type: audio/wav\r\nContent-Length: ${end-start+1}\r\n"+
                    "Content-Range: bytes $start-$end/${data.size}\r\nETag: \"$etag\"\r\nConnection: close\r\n\r\n")
                    .toByteArray(Charsets.US_ASCII))
                if(index==0)output.write(data,start,100) // body closes prematurely
                else if(index!=2)output.write(data,start,end-start+1)
                output.flush()
            }
        }
    }
    init{HttpsURLConnection.setDefaultSSLSocketFactory(clientContext.socketFactory)}
    fun read(start:Int,length:Int):ByteArray {
        val bytes=ByteArray(length)
        StorageAudioTransport.open(grant,AudioRange.resolve(grant.asset.size,start.toLong(),length.toLong())).use{stream->
            var offset=0
            while(offset<length){
                val count=stream.read(bytes,offset,length-offset)
                check(count>0);offset+=count
            }
        }
        return bytes
    }
    fun complete(){served.get(20,TimeUnit.SECONDS)}
    override fun close(){
        HttpsURLConnection.setDefaultSSLSocketFactory(original)
        listener.close()
        executor.shutdownNow()
        password.fill('\u0000')
    }
}
