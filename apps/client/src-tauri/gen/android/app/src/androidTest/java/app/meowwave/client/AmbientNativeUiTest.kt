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
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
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

    private fun sha(bytes:ByteArray)=MessageDigest.getInstance("SHA-256").digest(bytes).joinToString(""){"%02x".format(it.toInt() and 0xff)}
    private fun cache(key:String,value:JSONObject) { call("personal_cache_write",JSONObject().put("key",key).put("value",value)) }
    internal fun seed() {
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
        // Snapshots originate from the same profile-private projection the
        // actual offline app uses. No IPC stubs, no external services.
        val daily=UUID.randomUUID().toString();val station=UUID.randomUUID().toString()
        val collection=JSONObject().put("id",daily).put("kind","daily_mix").put("state","ready")
            .put("slot","2026-12-23").put("published_at","2026-12-23T00:00:00Z")
        val itemRows=JSONArray().put(JSONObject().put("position",0).put("recording_id",recording).put("recording",track))
        fun page(items:JSONArray)=JSONObject().put("items",items).put("has_more",false)
        cache("v1/me/recommendations/collections?limit=50&kind=daily_mix",page(JSONArray().put(collection)))
        for(kind in listOf("weekly_releases","acoustic","thematic","discovery","forgotten"))cache("v1/me/recommendations/collections?limit=50&kind=$kind",page(JSONArray()))
        cache("v1/me/recommendations/collections/$daily/items?limit=50",page(itemRows).put("collection",collection))
        cache("v1/me/recommendations/radios?limit=50",page(JSONArray().put(JSONObject().put("id",station).put("seed_kind","recording").put("seed_id",recording).put("title","Fixture Radio"))))
        cache("radio/recording/$recording",page(itemRows).put("station_id",station).put("snapshot_revision",1))
        cache("v1/me/listening/history?limit=50",page(JSONArray().put(JSONObject().put("id",UUID.randomUUID().toString()).put("recording_id",recording).put("started_at","2026-12-23T00:00:00Z").put("listened_ms",120000))))
        cache("v1/me/listening/stats?limit=50&dimension=recording&days=30",page(JSONArray().put(JSONObject().put("key",recording).put("dimension","recording").put("listened_ms",120000).put("qualified",1))))
        // Real PCM WAV and its verified local manifest, equivalent to a ready
        // offline recording. No synthetic MediaSession or player state.
        val samples=44100*30;val dataBytes=samples*2
        val wav=ByteBuffer.allocate(44+dataBytes).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("RIFF".toByteArray());putInt(36+dataBytes);put("WAVEfmt ".toByteArray());putInt(16);putShort(1);putShort(1)
            putInt(44100);putInt(88200);putShort(2);putShort(16);put("data".toByteArray());putInt(dataBytes)
        }.array()
        val digest=sha(wav);val audio=File(root,"audio")
        File(File(audio,"objects").apply{mkdirs()},digest).writeBytes(wav)
        File(File(audio,"ready").apply{mkdirs()},"$recording.json").writeText(JSONObject().put("version",1).put("recording_id",recording).put("object_key",digest).put("size_bytes",wav.size).put("mime_type","audio/wav").toString())
        val text=JSONObject().put("recording_id",recording).put("provider","lrclib").put("format","lrc").put("original",JSONObject().put("syncedLyrics","[00:00.00]Fixture first line\n[00:10.00]Fixture second line").put("plainLyrics","Fixture first line\nFixture second line").toString()).toString().toByteArray()
        File(File(root,"lyrics").apply{mkdirs()},"$recording.json").writeBytes((sha(text)+"\n").toByteArray()+text)
        // Actual large verified WebP in the ready background cache.
        val large=Bitmap.createBitmap(1024,1024,Bitmap.Config.ARGB_8888)
        @Suppress("DEPRECATION") val image=ByteArrayOutputStream().use{out->large.eraseColor(Color.rgb(38,60,90));assertTrue(large.compress(Bitmap.CompressFormat.WEBP,90,out));out.toByteArray()}
        large.recycle()
        File(File(root,"background-artwork/pinned").apply{mkdirs()},"release-$release.cache").writeBytes((sha(image)+"\n").toByteArray()+image)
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
        // Preserve the actual rendered screen before the finally block closes
        // the Activity. This fixture contains no real account data.
        runCatching { screenshot("failure-await") }
        val visible = mutableListOf<String>()
        scan(automation.rootInActiveWindow) { node ->
            node.text?.toString()?.takeIf{it.isNotBlank()}?.let{visible.add(it)}
            node.contentDescription?.toString()?.takeIf{it.isNotBlank()}?.let{visible.add(it)}
            false
        }
        android.util.Log.e("MeowWaveRuntime","Visible fixture labels: "+visible.distinct().take(40).joinToString(" | "))
        throw AssertionError("Native WebView never rendered: $text")
    }
    // Menu rows can move while the mobile header/scroll container settles.
    // Activate the exact native accessibility target instead of reusing a
    // transient screen coordinate, which can hit the neighbouring account row.
    private fun tapMenuItem(text:String) {
        val deadline=SystemClock.elapsedRealtime()+30_000
        fun clickable(node:AccessibilityNodeInfo):AccessibilityNodeInfo? {
            var parent:AccessibilityNodeInfo?=node
            while(parent!=null&&!parent.isClickable)parent=parent.parent
            return parent
        }
        while(SystemClock.elapsedRealtime()<deadline){
            val label=scan(automation.rootInActiveWindow){node->
                (node.text?.toString()?.trim()?.equals(text,true)==true ||
                    node.contentDescription?.toString()?.trim()?.equals(text,true)==true) &&
                    clickable(node)!=null
            }
            val target=label?.let(::clickable)
            if(target!=null){
                if(!target.isVisibleToUser){
                    target.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.id)
                }else if(target.performAction(AccessibilityNodeInfo.ACTION_CLICK)){
                    return
                }
            }
            SystemClock.sleep(250)
        }
        runCatching { screenshot("failure-menu") }
        throw AssertionError("Native menu item could not be activated: $text")
    }

    private fun tap(text:String) {
        val node=await(text,true)
        val bounds=Rect();node.getBoundsInScreen(bounds);assertFalse(bounds.isEmpty)
        tapAt(bounds.centerX().toFloat(),bounds.centerY().toFloat())
    }

    private fun tapAt(x:Float,y:Float) {
        val t=SystemClock.uptimeMillis()
        val down=MotionEvent.obtain(t,t,MotionEvent.ACTION_DOWN,x,y,0)
        val up=MotionEvent.obtain(t,t+50,MotionEvent.ACTION_UP,x,y,0)
        down.source=InputDevice.SOURCE_TOUCHSCREEN;up.source=InputDevice.SOURCE_TOUCHSCREEN
        try{assertTrue(automation.injectInputEvent(down,true));assertTrue(automation.injectInputEvent(up,true))}
        finally{down.recycle();up.recycle()}
    }

    private fun exactLabel(node:AccessibilityNodeInfo,text:String)=
        node.text?.toString()?.trim()?.equals(text,true)==true ||
            node.contentDescription?.toString()?.trim()?.equals(text,true)==true

    private fun scrollSettingsUp(screen:Rect) {
        val x=screen.centerX().toFloat()
        val start=screen.top+screen.height()*0.56f
        val end=screen.top+screen.height()*0.22f
        val downTime=SystemClock.uptimeMillis()
        for(step in 0..6){
            val action=when(step){
                0->MotionEvent.ACTION_DOWN
                6->MotionEvent.ACTION_UP
                else->MotionEvent.ACTION_MOVE
            }
            val event=MotionEvent.obtain(downTime,SystemClock.uptimeMillis(),action,x,
                start+(end-start)*step/6f,0)
            event.source=InputDevice.SOURCE_TOUCHSCREEN
            try{assertTrue(automation.injectInputEvent(event,true))}
            finally{event.recycle()}
            SystemClock.sleep(45)
        }
        // Scroll momentum must settle before obtaining new accessibility bounds.
        SystemClock.sleep(450)
    }

    /** At 320x640 the settings rows extend below the content viewport.
     * API29 WebView reports ACTION_CLICK success on a clipped virtual row
     * even if no page is opened. Use a real gesture and re-read the exact
     * label bounds above the persistent mini-player, then inject a real tap.
     * Retry only when the settings index is still displayed, never on a
     * different destination. The caller still asserts the rendered data. */
    private fun tapSettingsEntry(text:String) {
        await(text,true)
        repeat(4){
            val root=checkNotNull(automation.rootInActiveWindow)
            val screen=Rect().also{root.getBoundsInScreen(it)}
            assertFalse(screen.isEmpty)
            scrollSettingsUp(screen)
            val active=automation.rootInActiveWindow
            val label=scan(active){node->exactLabel(node,text)&&node.isVisibleToUser}
            val footer=scan(active){node->exactLabel(node,"Open player")&&node.isVisibleToUser}
            val back=scan(active){node->exactLabel(node,"Back")&&node.isVisibleToUser}
            val top=back?.let{Rect().also{r->it.getBoundsInScreen(r)}.bottom}
                ?.takeIf{it in screen.top..(screen.top+screen.height()/3)}?:screen.top
            val bottom=footer?.let{Rect().also{r->it.getBoundsInScreen(r)}.top}
                ?.takeIf{it in (screen.top+screen.height()/2)..screen.bottom}?:screen.bottom-screen.height()/5
            if(label!=null){
                val bounds=Rect().also{label.getBoundsInScreen(it)}
                if(!bounds.isEmpty && bounds.centerY()>top+6 && bounds.centerY()<bottom-6){
                    tapAt(bounds.centerX().toFloat(),bounds.centerY().toFloat())
                    val other=if(text=="Listening history")"Statistics" else "Listening history"
                    val deadline=SystemClock.elapsedRealtime()+2_000
                    while(SystemClock.elapsedRealtime()<deadline){
                        val settings=scan(automation.rootInActiveWindow){node->
                            (exactLabel(node,"Settings")&&!node.isClickable)||exactLabel(node,other)
                        }
                        if(settings==null)return
                        SystemClock.sleep(150)
                    }
                }
            }
        }
        runCatching { screenshot("failure-settings-entry") }
        throw AssertionError("Native settings entry could not be activated: $text")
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
            await("Daily mix")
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
            tap("Radio")
            await("Fixture Radio")
            screenshot("radio-stations")
            tap("Fixture Radio")
            await("Station tracks")
            await("Fixture Track")
            screenshot("radio")
            // Station open must not autoplay; explicit play enters the real
            // native queue and the available local WAV can start.
            assertNull(scan(automation.rootInActiveWindow){contains(it,"Open player")})
            tap("Play")
            await("Open player",true)
            tap("Open player")
            await("Lyrics",true)
            tap("Lyrics")
            await("Fixture first line")
            screenshot("lyrics")
            tap("Back")
            tap("Close player")
            tap("Home")
            tapMenuItem("Settings")
            tapSettingsEntry("Listening history")
            await("2 min")
            screenshot("history")
            tap("Back")
            tapSettingsEntry("Statistics")
            await("2 min")
            screenshot("statistics")
        }finally{
            activity?.let{a->instrumentation.runOnMainSync{a.finish();context.stopService(Intent(context,PlaybackService::class.java))}}
            instrumentation.waitForIdleSync()
            vault.write(original)
            PlaybackOwnership.publish(original)
            root.deleteRecursively()
        }
    }
}
