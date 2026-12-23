package app.meowwave.client

import android.graphics.Bitmap
import android.graphics.Color
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.io.ByteArrayOutputStream
import java.io.File
import java.security.MessageDigest
import java.util.UUID

/** Verified direct Storage HTTPS GETs for the two non-audio sidecars. No
 * source selection or production TLS relaxation. */
@RunWith(AndroidJUnit4::class)
class PersonalAssetsNativeTest {
    private val instrumentation=InstrumentationRegistry.getInstrumentation()
    private val context=instrumentation.targetContext
    private val profile=PlaybackProfile(UUID.randomUUID().toString(),UUID.randomUUID().toString())
    private val root=File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account)
    private fun activate(){PlaybackOwnership.publish(JSONObject().put("session",JSONObject().put("server",profile.server)
        .put("user",JSONObject().put("id",profile.account).put("status","active"))).toString())}
    private fun sha(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02x".format(it.toInt() and 0xff)}
    private fun cleanup(){PlaybackOwnership.publish(null);root.deleteRecursively()}

    @Suppress("DEPRECATION")
    @Test fun readyWebpIsPinnedAndInvalidDigestDoesNotReplaceIt(){
        activate()
        try{
            val id=UUID.randomUUID().toString();val cache=OfflineBackground(context,profile)
            assertNull(cache.read("release",id))
            // Actual WebP raster with sufficiently large dimensions for modern screens.
            val bitmap=Bitmap.createBitmap(1024,1024,Bitmap.Config.ARGB_8888)
            val bytes=ByteArrayOutputStream().use{out->
                bitmap.eraseColor(Color.rgb(24,52,84));assertTrue(bitmap.compress(Bitmap.CompressFormat.WEBP,90,out));out.toByteArray()
            }
            bitmap.recycle()
            StorageRangeFixture(instrumentation.context,bytes,sha(bytes),0,"image/webp","artwork",true).use{server->
                val read=checkNotNull(cache.fetch("release",id,server.grant,true))
                assertTrue(read.getString("artwork").startsWith("data:image/webp;base64,"))
                server.complete()
            }
            val saved=checkNotNull(OfflineBackground(context,profile).read("release",id,true)).getString("artwork")
            StorageRangeFixture(instrumentation.context,bytes,"0".repeat(64),0,"image/webp","artwork",true).use{server->
                assertThrows(IllegalArgumentException::class.java){cache.fetch("release",id,server.grant,true)}
                server.complete()
            }
            assertEquals(saved,cache.read("release",id,true)?.getString("artwork"))
            PlaybackOwnership.publish(null)
            assertThrows(PlaybackFailure::class.java){cache.read("release",id)}
        }finally{cleanup()}
    }

    @Test fun readyLyricsRetainOriginalAndDeviceOffsetOffline(){
        activate()
        try{
            val id=UUID.randomUUID().toString();val cache=OfflineLyrics(context,profile)
            val original=JSONObject().put("syncedLyrics","[00:04.25]Example").put("plainLyrics","Example")
            val data=JSONObject().put("recording_id",id).put("provider","lrclib").put("format","lrc").put("original",original.toString()).toString().toByteArray()
            assertNull(cache.read(id))
            StorageRangeFixture(instrumentation.context,data,sha(data),0,"application/json","lyrics",true).use{server->
                val resolved=cache.fetch(id,server.grant)
                assertEquals("[00:04.25]Example",resolved.getString("text"));assertFalse(resolved.getBoolean("cached"));server.complete()
            }
            cache.setOffset(id,-100)
            val offline=checkNotNull(OfflineLyrics(context,profile).read(id))
            assertEquals("[00:04.25]Example",offline.getString("text"));assertEquals(-100,offline.getInt("offset_ms"));assertTrue(offline.getBoolean("cached"))
            val other=UUID.randomUUID().toString()
            StorageRangeFixture(instrumentation.context,data,sha(data),0,"application/json","lyrics",true).use{server->
                assertThrows(IllegalArgumentException::class.java){cache.fetch(other,server.grant)};server.complete()
            }
            assertNull(cache.read(other))
            assertThrows(IllegalArgumentException::class.java){cache.setOffset(id,10001)}
        }finally{cleanup()}
    }
}
