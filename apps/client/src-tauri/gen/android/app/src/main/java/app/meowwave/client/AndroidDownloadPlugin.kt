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
    private val executor=Executors.newSingleThreadExecutor()
    private val account=PlaybackAccountBridge(activity.applicationContext)

    @Command
    fun downloadControl(invoke:Invoke){
        executor.execute {
            try {
                val request=JSONObject().put("action","download_control").put("command",invoke.getArgs())
                val reply=account.request(request)
                if(reply.has("error"))invoke.resolve(AccountTransport.failure(reply.getString("error")))
                else invoke.resolve(JSObject(reply.getJSONObject("value").toString()))
            } catch(_:Exception){invoke.resolve(AccountTransport.failure("DOWNLOAD_UNAVAILABLE"))}
        }
    }

    override fun onDestroy(activity: AppCompatActivity) { executor.shutdown() }
}
