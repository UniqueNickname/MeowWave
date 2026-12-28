package app.meowwave.client

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.Base64
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.InputStream

/** Only fixed authenticated catalog artwork routes may return images, never
 * user-supplied URLs. Decode before exposing a bounded raster to the WebView. */
internal object CatalogArtworkTransport {
    private val path = Regex("/v1/catalog/(artists|releases|recordings)/[0-9a-fA-F-]{36}/artwork")
    private val album = Regex("/v1/catalog/artists/[0-9a-fA-F-]{36}/albums/[a-zA-Z0-9_-]{1,512}/artwork")
    fun accepts(method: String, uri: java.net.URI) = method == "GET" && uri.query == null &&
        (path.matches(uri.path) || album.matches(uri.path))
    fun decode(input: InputStream, mime: String): String {
        require(mime.substringBefore(';').trim().lowercase() in setOf("image/jpeg","image/png","image/webp"))
        val data = readBounded(input, 2 * 1024 * 1024)
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(data,0,data.size,bounds)
        require(bounds.outWidth in 1..8192 && bounds.outHeight in 1..8192)
        var sample = 1
        while(maxOf(bounds.outWidth,bounds.outHeight)/sample>512) sample *= 2
        val bitmap=BitmapFactory.decodeByteArray(data,0,data.size,BitmapFactory.Options().apply { inSampleSize=sample }) ?: error("invalid artwork")
        return try {
            val result=ByteArrayOutputStream()
            check(bitmap.compress(Bitmap.CompressFormat.JPEG,82,result))
            val bytes=result.toByteArray()
            require(bytes.size <= 256 * 1024)
            val digest=java.security.MessageDigest.getInstance("SHA-256").digest(data).joinToString(""){"%02x".format(it.toInt() and 0xff)}
            JSONObject().put("artwork","data:image/jpeg;base64,"+Base64.encodeToString(bytes,Base64.NO_WRAP)).put("source_digest",digest).put("source_size",data.size).toString()
        } finally { bitmap.recycle() }
    }
}
