package app.meowwave.client

import android.content.Context
import app.tauri.plugin.JSObject
import org.json.JSONObject

/** JNI-only account bridge for the native playback service. */
internal class PlaybackAccountBridge(context: Context) {
    private val backend = AccountBackend(context.applicationContext)

    @Suppress("unused") // Invoked through JNI, never exposed to JavaScript.
    fun dispatch(action: String, data: String): String = backend.dispatch(action, JSObject(data)).toString()

    private external fun nativeRequest(input: String): String?

    fun request(input: JSONObject): JSONObject = JSONObject(
        nativeRequest(input.toString()) ?: """{"error":"UNEXPECTED_RESPONSE"}"""
    )

    companion object {
        init { System.loadLibrary("meowwave_client") }
    }
}
