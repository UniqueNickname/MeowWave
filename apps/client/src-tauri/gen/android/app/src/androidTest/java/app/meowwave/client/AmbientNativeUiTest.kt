package app.meowwave.client

import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.Rect
import android.os.SystemClock
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.accessibility.AccessibilityNodeInfo
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import app.tauri.plugin.JSObject
import java.io.File
import java.util.UUID
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

/** Real Activity/WebView + encrypted test-only account and SQLite projection.
 * No frontend IPC mock or production authentication bypass. */
@RunWith(AndroidJUnit4::class)
class AmbientNativeUiTest {
    private val instrumentation=InstrumentationRegistry.getInstrumentation()
    private val context=instrumentation.targetContext
    private val profile=PlaybackFixture.profile
    private val vault=AccountVault(context)
    private val automation get()=instrumentation.uiAutomation
    private val root=File(File(File(context.noBackupFilesDir,"profiles"),profile.server),profile.account)

    private fun call(action:String,data:JSONObject=JSONObject())=AccountProjection(context).run(JSObject(data.toString()).apply{
        put("server",profile.server);put("account",profile.account);put("action",action)
    })

    private fun seed() {
        val artist=UUID.randomUUID().toString()
        val release=UUID.randomUUID().toString()
        val group=UUID.randomUUID().toString()
        val recording=UUID.randomUUID().toString()
        val playlist=UUID.randomUUID().toString()
        val item=UUID.randomUUID().toString()
        val credit=JSONObject().put("id",artist).put("name","Fixture Artist")
        val track=JSONObject().put("id",recording).put("title","Fixture Track").put("duration_ms",196000)
            .put("artists",JSONArray().put(credit)).put("metadata",JSONObject().put("release_id",release).put("album_title","Fixture Album"))
        val album=JSONObject().put("release",JSONObject().put("id",release).put("group_id",group).put("title","Fixture Album")
            .put("artists",JSONArray().put(credit)).put("type","album"))
            .put("tracks",JSONArray().put(JSONObject().put("recording_id",recording).put("disc",1).put("position",1)))
        fun row(kind:String,id:String,payload:JSONObject,playlistId:String?=null)=JSONObject().put("kind",kind).put("key",id)
            .put("version",1).put("payload",payload).put("playlist_id",playlistId ?: JSONObject.NULL)
        val rows=JSONArray().put(row("recording",recording,track)).put(row("release",release,album))
            .put(row("playlist",playlist,JSONObject().put("id",playlist).put("title","Ambient Fixture Playlist").put("item_count",1).put("revision",1).put("cover_recording_id",recording)))
            .put(row("playlist_item",item,JSONObject().put("id",item).put("playlist_id",playlist).put("recording_id",recording).put("position",0),playlist))
            .put(row("like",recording,JSONObject().put("active",true)))
        val request=UUID.randomUUID().toString();val snapshot=UUID.randomUUID().toString()
        call("begin",JSONObject().put("request_id",request))
        call("opened",JSONObject().put("request_id",request).put("snapshot_id",snapshot).put("snapshot_cursor","fixture"))
        call("stage",JSONObject().put("snapshot_id",snapshot).put("rows",rows).put("bytes",2048).put("expected_count",0)
            .put("expected_page",JSONObject.NULL).put("next_page",JSONObject.NULL))
        // App-private offline thumbnail, exactly the ready cache read path.
        val dir=File(root,"artwork-thumbs").apply{mkdirs()}
        val bitmap=Bitmap.createBitmap(192,192,Bitmap.Config.ARGB_8888)
        try {
            bitmap.eraseColor(Color.rgb(215,51,129))
            File(dir,"$release.jpg").outputStream().use{assertTrue(bitmap.compress(Bitmap.CompressFormat.JPEG,80,it))}
        } finally { bitmap.recycle() }
    }

    private fun scan(node:AccessibilityNodeInfo?,predicate:(AccessibilityNodeInfo)->Boolean):AccessibilityNodeInfo? {
        if(node==null)return null
        if(predicate(node))return node
        for(i in 0 until node.childCount) {
            val result=scan(node.getChild(i),predicate)
            if(result!=null)return result
        }
        return null
    }
    private fun contains(node:AccessibilityNodeInfo,text:String)=node.text?.toString()?.contains(text,true)==true ||
        node.contentDescription?.toString()?.contains(text,true)==true
    private fun await(text:String,clickable:Boolean=false):AccessibilityNodeInfo {
        val deadline=SystemClock.elapsedRealtime()+30_000
        while(SystemClock.elapsedRealtime()<deadline){
            fun button(node:AccessibilityNodeInfo):AccessibilityNodeInfo? {
                var parent:AccessibilityNodeInfo?=node
                while(parent!=null&&!parent.isClickable)parent=parent.parent
                return parent
            }
            val node=scan(automation.rootInActiveWindow){contains(it,text)&&(!clickable||button(it)!=null)}
            if(node!=null)return if(clickable)checkNotNull(button(node)) else node
            SystemClock.sleep(250)
        }
        throw AssertionError("Native WebView never rendered: $text")
    }
    private fun tap(text:String) {
        val node=await(text,true)
        val bounds=Rect();node.getBoundsInScreen(bounds);assertFalse(bounds.isEmpty)
        val t=SystemClock.uptimeMillis()
        val down=MotionEvent.obtain(t,t,MotionEvent.ACTION_DOWN,bounds.centerX().toFloat(),bounds.centerY().toFloat(),0)
        val up=MotionEvent.obtain(t,t+50,MotionEvent.ACTION_UP,bounds.centerX().toFloat(),bounds.centerY().toFloat(),0)
        down.source=InputDevice.SOURCE_TOUCHSCREEN;up.source=InputDevice.SOURCE_TOUCHSCREEN
        try{assertTrue(automation.injectInputEvent(down,true));assertTrue(automation.injectInputEvent(up,true))}
        finally{down.recycle();up.recycle()}
    }
    /** The fixture JPEG has a distinctive magenta swatch. Verify actual
     * composited pixels, not just a DOM image which might have zero height.
     * This works without evaluating JS from the instrumentation process. */
    private fun awaitArtwork(screen:String) {
        val deadline=SystemClock.elapsedRealtime()+20_000
        var maxMatches=0
        while(SystemClock.elapsedRealtime()<deadline){
            val bitmap=automation.takeScreenshot()
            if(bitmap!=null){
                try{
                    val pixels=IntArray(bitmap.width*bitmap.height)
                    bitmap.getPixels(pixels,0,bitmap.width,0,0,bitmap.width,bitmap.height)
                    var matches=0
                    for(y in 0 until bitmap.height step 4)for(x in 0 until bitmap.width step 4){
                        val c=pixels[y*bitmap.width+x]
                        if(kotlin.math.abs(Color.red(c)-215)<12 && kotlin.math.abs(Color.green(c)-51)<12 && kotlin.math.abs(Color.blue(c)-129)<12)matches++
                    }
                    maxMatches=maxOf(maxMatches,matches)
                    if(matches>=100)return
                }finally{bitmap.recycle()}
            }
            SystemClock.sleep(300)
        }
        screenshot("$screen-missing-artwork")
        throw AssertionError("Fixture JPEG never appeared at $screen (max $maxMatches matching screen pixels)")
    }

    private fun screenshot(name:String) {
        SystemClock.sleep(350)
        val bitmap=checkNotNull(automation.takeScreenshot())
        try { File(context.filesDir,"meowwave-ui-$name.png").outputStream().use { assertTrue(bitmap.compress(Bitmap.CompressFormat.PNG,100,it)) } }
        finally{bitmap.recycle()}
    }

    @Test fun signedInActivityRendersHomeLibraryPlaylistAndBack() {
        val original=vault.read() ?: error("login smoke must initialize the vault")
        var activity:android.app.Activity?=null
        try{
            root.deleteRecursively()
            seed()
            vault.write(PlaybackFixture.vault)
            activity=instrumentation.startActivitySync(Intent().setClassName(context.packageName,"app.meowwave.client.MainActivity")
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            await("Ambient Fixture Playlist")
            android.util.Log.i("MeowWaveRuntime","Native visual fixture: home rendered, checking cover pixels")
            awaitArtwork("home")
            screenshot("home")
            android.util.Log.i("MeowWaveRuntime","Native visual fixture: home accepted")
            tap("Library")
            await("New playlist")
            await("Ambient Fixture Playlist")
            awaitArtwork("library")
            screenshot("library")
            android.util.Log.i("MeowWaveRuntime","Native visual fixture: library accepted")
            tap("Ambient Fixture Playlist")
            await("Fixture Track")
            awaitArtwork("playlist")
            screenshot("playlist")
            android.util.Log.i("MeowWaveRuntime","Native visual fixture: playlist accepted")
            // Native Android Back, not a synthetic browser history event.
            val time=SystemClock.uptimeMillis()
            assertTrue(automation.injectInputEvent(KeyEvent(time,time,KeyEvent.ACTION_DOWN,KeyEvent.KEYCODE_BACK,0),true))
            assertTrue(automation.injectInputEvent(KeyEvent(time,time+50,KeyEvent.ACTION_UP,KeyEvent.KEYCODE_BACK,0),true))
            await("New playlist")
        }finally{
            activity?.let{a->instrumentation.runOnMainSync{a.finish()}}
            instrumentation.waitForIdleSync()
            vault.write(original)
            PlaybackOwnership.publish(original)
            root.deleteRecursively()
        }
    }
}
