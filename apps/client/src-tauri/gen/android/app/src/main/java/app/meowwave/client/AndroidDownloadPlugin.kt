package app.meowwave.client

import android.app.Activity
import androidx.appcompat.app.AppCompatActivity
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import org.json.JSONObject
import java.util.concurrent.Executors

/** The WebView can only pass the typed Rust download control. Credentials,
 * granted endpoints, file paths and background worker actions never cross IPC. */
@TauriPlugin
class AndroidDownloadPlugin(activity: Activity): Plugin(activity) {
    private val mainActivity = activity as? MainActivity
    private val appContext=activity.applicationContext
    private val mediaExecutor=Executors.newSingleThreadExecutor()
    private val executor=Executors.newSingleThreadExecutor()
    private val account=PlaybackAccountBridge(activity.applicationContext)

    @Command
    fun downloadControl(invoke:Invoke){
        executor.execute {
            try {
                val request=JSONObject().put("action","download_control").put("command",invoke.getArgs())
                val reply=account.request(request)
                if(reply.has("error"))invoke.resolve(AccountTransport.failure(reply.getString("error")))
                else {
                    val result=reply.getJSONObject("value")
                    val action=request.getJSONObject("command").getString("action")
                    if(result.optInt("pending_count")>0 && action in DownloadNotification.manualActions){
                        mainActivity?.runOnUiThread { mainActivity.requestDownloadNotifications() }
                    }
                    invoke.resolve(JSObject(result.toString()))
                }
            } catch(_:Exception){invoke.resolve(AccountTransport.failure("DOWNLOAD_UNAVAILABLE"))}
        }
    }

    @Command
    fun lyricsControl(invoke:Invoke) {
        mediaExecutor.execute {
            try {
                val args=invoke.getArgs()
                val id=canonicalUuid(args.getString("recording_id"))
                val active=account.request(JSONObject().put("action","profile"))
                if(active.has("error"))throw PlaybackFailure(active.getString("error"))
                val profile=PlaybackProfile.fromJson(active.getJSONObject("value"))
                val cache=OfflineLyrics(appContext,profile)
                val result=when(args.getString("action")) {
                    "offset"->cache.setOffset(id,args.getInt("offset_ms"))
                    "read"->{
                        val previous=cache.read(id)
                        if(previous!=null || args.optBoolean("local_only"))previous else {
                            val request=JSONObject().put("action","lyrics_grant").put("profile",profile.json()).put("recording_id",id)
                            val reply=account.request(request)
                            if(reply.has("error"))throw PlaybackFailure(reply.getString("error"))
                            reply.optJSONObject("value")?.let{cache.fetch(id,StorageAudioGrant.parse(it,lyrics=true))}
                        }
                    }
                    else -> error("invalid lyrics action")
                }
                PlaybackOwnership.whileOwned(profile){invoke.resolve(JSObject().apply{put("result",result?:JSONObject.NULL)})}
            }catch(error:Exception){invoke.resolve(AccountTransport.failure(if(error is PlaybackFailure)error.code else "LYRICS_UNAVAILABLE"))}
        }
    }

    @Command
    fun backgroundControl(invoke:Invoke) {
        mediaExecutor.execute {
            try {
                val args=invoke.getArgs()
                var id=canonicalUuid(args.getString("id"));var kind=args.getString("kind")
                require(kind in setOf("release","recording","artist"))
                val active=account.request(JSONObject().put("action","profile"))
                if(active.has("error"))throw PlaybackFailure(active.getString("error"))
                val profile=PlaybackProfile.fromJson(active.getJSONObject("value"))
                // Downloaded albums pin by release, so a playing recording
                // uses the same verified background while offline.
                if(kind=="recording") {
                    val request=JSObject(profile.json().put("action","recording").put("entity_id",id).toString())
                    val release=AccountProjection(appContext).run(request).optJSONObject("recording")?.optJSONObject("metadata")?.optString("release_id")?.takeIf{it.isNotBlank()&&it!="null"}
                    if(release!=null){id=canonicalUuid(release);kind="release"}
                }
                val cache=OfflineBackground(appContext,profile)
                val old=cache.read(kind,id)
                val result=if(old!=null||args.optBoolean("local_only"))old else {
                    val request=JSONObject().put("action","background_grant").put("profile",profile.json()).put("kind",kind).put("id",id)
                    val reply=account.request(request)
                    if(reply.has("error"))throw PlaybackFailure(reply.getString("error"))
                    reply.optJSONObject("value")?.let{cache.fetch(kind,id,StorageAudioGrant.parse(it,true),false)}
                }
                PlaybackOwnership.whileOwned(profile){invoke.resolve(JSObject().apply{put("result",result?:JSONObject.NULL)})}
            }catch(error:Exception){invoke.resolve(AccountTransport.failure(if(error is PlaybackFailure)error.code else "ARTWORK_UNAVAILABLE"))}
        }
    }

    override fun onDestroy(activity: AppCompatActivity) { executor.shutdown();mediaExecutor.shutdown() }
}
