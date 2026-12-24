package app.meowwave.client

import android.graphics.Color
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
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(statusBarStyle=SystemBarStyle.dark(Color.TRANSPARENT),navigationBarStyle=SystemBarStyle.dark(Color.TRANSPARENT))
        super.onCreate(savedInstanceState)
        val content = findViewById<View>(android.R.id.content)
        content.setBackgroundColor(Color.rgb(14,18,38))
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
