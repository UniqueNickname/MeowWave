# Add project specific ProGuard rules here.
# You can control the set of applied configuration files using the
# proguardFiles setting in build.gradle.
#
# For more details, see
#   http://developer.android.com/guide/developing/tools/proguard.html

# If your project uses WebView with JS, uncomment the following
# and specify the fully qualified class name to the JavaScript interface
# class:
#-keepclassmembers class fqcn.of.javascript.interface.for.webview {
#   public *;
#}

# Uncomment this to preserve the line number information for
# debugging stack traces.
#-keepattributes SourceFile,LineNumberTable

# If you keep the line number information, uncomment this to
# hide the original source file name.
#-renamesourcefileattribute SourceFile
# Registered by class name and Tauri command annotations.
-keep class app.meowwave.client.AndroidAccountPlugin { *; }
# JNI service dispatch must survive release shrinking.
-keep class app.meowwave.client.PlaybackAccountBridge { *; }
-keep class app.meowwave.client.AndroidPlaybackPlugin { *; }

-keep class app.meowwave.client.AndroidDownloadPlugin { *; }
-keep class app.meowwave.client.DownloadWorker { public <init>(android.content.Context, androidx.work.WorkerParameters); }
