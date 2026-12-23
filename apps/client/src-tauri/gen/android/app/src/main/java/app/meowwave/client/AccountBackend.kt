package app.meowwave.client

import android.content.Context
import android.os.Build
import app.tauri.plugin.JSObject
import org.json.JSONObject

/** Application context is sufficient for a native service, including a cold
 * process restart. Only the Rust account core can authorize Storage requests.
 */
internal class AccountBackend(context: Context) {
    private val vault = AccountVault(context.applicationContext)
    private val projection = AccountProjection(context.applicationContext)

    fun dispatch(action: String, args: JSObject): JSObject {
        return try {
            when (action) {
                "readAccount" -> JSObject().apply {
                    val value = vault.read()
                    PlaybackOwnership.publish(value)
                    put("value", value ?: JSONObject.NULL)
                    put("device_name", Build.MODEL)
                }
                "writeAccount" -> JSObject().apply {
                    val value = args.getString("value")
                    vault.write(value)
                    PlaybackOwnership.publish(value)
                }
                "requestAccount" -> AccountTransport.request(args)
                "projectAccount" -> projection.run(args)
                else -> AccountTransport.failure("UNEXPECTED_RESPONSE")
            }
        } catch (_: Exception) {
            if (action == "readAccount" || action == "writeAccount") PlaybackOwnership.publish(null)
            AccountTransport.failure(when (action) {
                "readAccount", "writeAccount" -> "CREDENTIAL_STORAGE_UNAVAILABLE"
                "projectAccount" -> "SYNC_STORAGE_UNAVAILABLE"
                else -> "UNEXPECTED_RESPONSE"
            })
        }
    }

}
