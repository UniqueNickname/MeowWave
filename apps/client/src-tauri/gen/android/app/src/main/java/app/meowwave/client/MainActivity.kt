package app.meowwave.client

import android.graphics.Color
import android.graphics.drawable.GradientDrawable
import android.os.Build
import android.os.Bundle
import android.util.Log
import android.webkit.WebView
import android.view.View
import android.view.ViewGroup
import androidx.activity.OnBackPressedCallback
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
    private val notifications = registerForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.RequestPermission()
    ) { /* Downloads also work without notification permission. */ }

    internal fun requestDownloadNotifications() {
        if (Build.VERSION.SDK_INT < 33 || isFinishing || isDestroyed || !hasWindowFocus()) return
        val permission = android.Manifest.permission.POST_NOTIFICATIONS
        val prefs = getPreferences(MODE_PRIVATE)
        if (checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED ||
            prefs.getBoolean("asked_download_notifications", false)) return
        notifications.launch(permission)
        prefs.edit().putBoolean("asked_download_notifications", true).apply()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(statusBarStyle=SystemBarStyle.dark(Color.TRANSPARENT),navigationBarStyle=SystemBarStyle.dark(Color.TRANSPARENT))
        super.onCreate(savedInstanceState)
        val content = findViewById<View>(android.R.id.content)
        // The native system bars sit outside the WebView's padded safe area.
        // Match the Ambient Glass palette without drawing fake system chrome.
        content.background = GradientDrawable(
            GradientDrawable.Orientation.TOP_BOTTOM,
            intArrayOf(Color.rgb(30, 28, 79), Color.rgb(9, 13, 33))
        )
        ViewCompat.setOnApplyWindowInsetsListener(content) { view, windowInsets ->
            val insets = windowInsets.getInsets(
                WindowInsetsCompat.Type.systemBars() or
                    WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
            )
            view.setPadding(insets.left, insets.top, insets.right, insets.bottom)
            WindowInsetsCompat.CONSUMED
        }
        ViewCompat.requestApplyInsets(content)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val web = findWebView(content)
                fun systemBack() {
                    isEnabled = false
                    try { onBackPressedDispatcher.onBackPressed() }
                    finally { isEnabled = true }
                }
                if (web == null) {
                    systemBack()
                    return
                }
                web.evaluateJavascript(
                    "(() => { const sheets = document.querySelectorAll('dialog[open]'); " +
                        "if (!sheets.length) return false; " +
                        "sheets[sheets.length - 1].dispatchEvent(new Event('cancel', {cancelable:true})); return true; })()"
                ) { closed ->
                    if (closed != "true") {
                        if (web.canGoBack()) web.goBack() else systemBack()
                    }
                }
            }
        })
        Log.i("MeowWaveRuntime", "API=${Build.VERSION.SDK_INT} ABI=${Build.SUPPORTED_ABIS.firstOrNull()} WebView=${WebView.getCurrentWebViewPackage()?.versionName ?: "unknown"}")
    }

    private fun findWebView(view: View): WebView? {
        if (view is WebView) return view
        if (view is ViewGroup) {
            for (index in 0 until view.childCount) {
                val match = findWebView(view.getChildAt(index))
                if (match != null) return match
            }
        }
        return null
    }
}
