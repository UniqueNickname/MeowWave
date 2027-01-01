package app.meowwave.client

import android.content.Context
import android.os.Build
import app.tauri.plugin.JSObject
import org.json.JSONObject

/** Application context is sufficient for a native service, including a cold
 * process restart. Only the Rust account core can authorize Storage requests.
 */
internal class AccountBackend(context: Context) {
    private val appContext = context.applicationContext
    private val vault = AccountVault(context.applicationContext)
    private val projection = AccountProjection(context.applicationContext)

    fun dispatch(action: String, args: JSObject): JSObject {
        return try {
            when (action) {
                "readAccount" -> JSObject().apply {
                    val value = vault.read()
                    publish(value)
                    put("value", value ?: JSONObject.NULL)
                    put("device_name", Build.MODEL)
                }
                "writeAccount" -> JSObject().apply {
                    val value = args.getString("value")
                    vault.write(value)
                    publish(value)
                }
                "requestAccount" -> AccountTransport.request(args)
                "projectAccount" -> projection.run(args).also {
                    val operation=args.getString("action")
                    val changed = operation in setOf("enqueue_like","enqueue_collection","playlist_mutate") ||
                        operation=="downloads_control" && args.getJSONObject("command").getString("action")!="read" ||
                        operation=="downloads_work" && args.getJSONObject("command").getString("action")=="corrupt" ||
                        operation=="stage" && args.isNull("next_page") ||
                        operation=="pull" && args.getJSONArray("rows").length()>0
                    if(changed) {
                        val profile=PlaybackOwnership.current()
                        if(profile!=null && profile.server==args.getString("server") && profile.account==args.getString("account")) {
                            val manual = operation=="downloads_control" && it.optInt("pending_count")>0 &&
                                args.getJSONObject("command").getString("action") in DownloadNotification.manualActions
                            runCatching { DownloadScheduler.kick(appContext,profile,manual=manual) }
                        }
                    }
                }
                else -> AccountTransport.failure("UNEXPECTED_RESPONSE")
            }
        } catch (_error: Exception) {
            if (action == "readAccount" || action == "writeAccount") publish(null)
            AccountTransport.failure(if (_error is PlaybackFailure) _error.code else when (action) {
                "readAccount", "writeAccount" -> "CREDENTIAL_STORAGE_UNAVAILABLE"
                "projectAccount" -> "SYNC_STORAGE_UNAVAILABLE"
                else -> "UNEXPECTED_RESPONSE"
            })
        }
    }

    private fun publish(value:String?){
        val previous=PlaybackOwnership.current()
        PlaybackOwnership.publish(value)
        val current=PlaybackOwnership.current()
        if(previous!=current){
            if(previous!=null)runCatching{DownloadScheduler.cancel(appContext,previous)}
            if(current!=null)runCatching{DownloadScheduler.activate(appContext,current)}
        }
    }
}
