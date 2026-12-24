package app.meowwave.client

import android.app.Activity
import android.content.ComponentName
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import androidx.appcompat.app.AppCompatActivity
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.SessionResult
import androidx.media3.session.SessionToken
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.common.util.concurrent.ListenableFuture
import java.util.concurrent.Executor
import java.util.concurrent.atomic.AtomicBoolean

/** The Activity controls the same native MediaSession as the notification. */
@UnstableApi
@TauriPlugin
class AndroidPlaybackPlugin(private val activity: Activity) : Plugin(activity) {
    private val handler = Handler(Looper.getMainLooper())
    private val executor = Executor { handler.post(it) }
    private var connection: ListenableFuture<MediaController>? = null

    private fun controller(): ListenableFuture<MediaController> {
        val existing = connection
        if (existing != null && !existing.isCancelled) {
            if (!existing.isDone || runCatching { existing.get().isConnected }.getOrDefault(false)) return existing
            MediaController.releaseFuture(existing)
        }
        val context = activity.applicationContext
        val token = SessionToken(context, ComponentName(context, PlaybackService::class.java))
        return MediaController.Builder(context, token).buildAsync().also { connection = it }
    }

    @Command
    fun playbackRequest(invoke: Invoke) {
        val complete = AtomicBoolean(false)
        fun finish(result: JSObject) {
            if (complete.compareAndSet(false,true)) invoke.resolve(result)
        }
        handler.post {
            try {
                val request = invoke.getArgs().toString()
                val future = controller()
                future.addListener({
                    if (complete.get()) return@addListener
                    try {
                        val args = Bundle().apply { putString("request",request) }
                        val reply = future.get().sendCustomCommand(PlaybackService.REQUEST, args)
                        reply.addListener({
                            try {
                                val result = reply.get()
                                if (result.resultCode == SessionResult.RESULT_SUCCESS) {
                                    val data = result.extras.getString("response")
                                    finish(if (data == null) AccountTransport.failure("UNEXPECTED_RESPONSE") else JSObject(data))
                                } else finish(AccountTransport.failure(result.extras.getString("error") ?: "AUDIO_PLAYER_UNAVAILABLE"))
                            } catch (_: Exception) { finish(AccountTransport.failure("AUDIO_PLAYER_UNAVAILABLE")) }
                        }, executor)
                    } catch (_: Exception) { finish(AccountTransport.failure("AUDIO_PLAYER_UNAVAILABLE")) }
                }, executor)
            } catch (_: Exception) { finish(AccountTransport.failure("AUDIO_PLAYER_UNAVAILABLE")) }
        }
        handler.postDelayed({ finish(AccountTransport.failure("AUDIO_PLAYER_TIMEOUT")) }, 30_000)
    }

    override fun onDestroy(activity: AppCompatActivity) {
        connection?.let(MediaController::releaseFuture)
        connection = null
    }
}
