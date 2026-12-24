package app.meowwave.client

import android.app.Activity
import androidx.activity.result.ActivityResult
import androidx.appcompat.app.AppCompatActivity
import java.util.concurrent.atomic.AtomicBoolean
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.zxing.client.android.Intents
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import java.util.concurrent.Executors

/** Internal Kotlin bridge; only the narrow Rust account commands are in ACL. */
@TauriPlugin
class AndroidAccountPlugin(private val activity: Activity) : Plugin(activity) {
    private val executor = Executors.newSingleThreadExecutor()
    private val backend = AccountBackend(activity.applicationContext)
    private val foreground = AtomicBoolean(true)

    override fun onPause(activity: AppCompatActivity) {
        foreground.set(false)
    }

    override fun onResume(activity: AppCompatActivity) {
        foreground.set(true)
    }

    @Command
    fun accountForeground(invoke: Invoke) {
        invoke.resolve(JSObject().apply { put("foreground", foreground.get()) })
    }

    private fun dispatch(action: String, invoke: Invoke) {
        executor.execute {
            invoke.resolve(backend.dispatch(action, invoke.getArgs()))
        }
    }

    @Command
    fun readAccount(invoke: Invoke) = dispatch("readAccount", invoke)

    @Command
    fun writeAccount(invoke: Invoke) = dispatch("writeAccount", invoke)

    @Command
    fun requestAccount(invoke: Invoke) = dispatch("requestAccount", invoke)

    @Command
    fun projectAccount(invoke: Invoke) = dispatch("projectAccount", invoke)

    @Command
    fun scanAccount(invoke: Invoke) {
        activity.runOnUiThread {
            try {
                val current = presentingActivity(invoke)
                if (current == null || current.isFinishing || current.isDestroyed) {
                    invoke.resolve(AccountTransport.failure("CAMERA_UNAVAILABLE"))
                    return@runOnUiThread
                }
                val options = ScanOptions()
                    .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                    .setBeepEnabled(false)
                    .setOrientationLocked(false)
                    .setPrompt(invoke.getArgs().getString("prompt"))
                // CaptureActivity asks for camera permission only when launched.
                startActivityForResult(invoke, options.createScanIntent(current), "scannedAccount")
            } catch (_: Exception) {
                invoke.resolve(AccountTransport.failure("CAMERA_UNAVAILABLE"))
            }
        }
    }

    @ActivityCallback
    fun scannedAccount(invoke: Invoke, result: ActivityResult) {
        try {
            if (result.data?.getBooleanExtra(Intents.Scan.MISSING_CAMERA_PERMISSION, false) == true) {
                invoke.resolve(AccountTransport.failure("CAMERA_UNAVAILABLE"))
                return
            }
            val scanned = ScanContract().parseResult(result.resultCode, result.data)
            val value = scanned.contents
            if (value != null && scanned.formatName != ScanOptions.QR_CODE) {
                invoke.resolve(AccountTransport.failure("CAMERA_UNAVAILABLE"))
                return
            }
            val response = JSObject().apply { put("value", value ?: org.json.JSONObject.NULL) }
            invoke.resolve(response)
        } catch (_: Exception) {
            invoke.resolve(AccountTransport.failure("CAMERA_UNAVAILABLE"))
        }
    }
}
