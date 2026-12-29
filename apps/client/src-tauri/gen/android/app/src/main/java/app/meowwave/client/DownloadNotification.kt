package app.meowwave.client

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.text.format.Formatter
import androidx.work.ForegroundInfo

internal class DownloadNotification(private val context: Context) {
    companion object {
        val manualActions = setOf("enqueue", "enqueue_playlist", "enqueue_release", "retry", "upgrade")
    }

    private val builder by lazy {
        val channel = NotificationChannel("downloads", context.getString(R.string.download_channel),
            NotificationManager.IMPORTANCE_LOW)
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        val open = Intent(context, MainActivity::class.java).setAction(Intent.ACTION_MAIN)
            .addCategory(Intent.CATEGORY_LAUNCHER)
        Notification.Builder(context, channel.id)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(context.getString(R.string.download_track))
            .setContentIntent(PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE))
            .setCategory(Notification.CATEGORY_PROGRESS)
            .setShowWhen(false).setOnlyAlertOnce(true).setOngoing(true)
            .apply {
                if (Build.VERSION.SDK_INT >= 31) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
            }
    }

    fun preparing(): ForegroundInfo =
        info(context.getString(R.string.download_preparing), 0, true)

    fun progress(bytes: Long, size: Long): ForegroundInfo {
        val percent = (100.0 * bytes / size).toInt().coerceIn(0, 100)
        val text = context.getString(R.string.download_progress, percent,
            Formatter.formatShortFileSize(context, bytes), Formatter.formatShortFileSize(context, size))
        return info(text, percent, false)
    }

    private fun info(text: String, percent: Int, preparing: Boolean): ForegroundInfo {
        val notification = builder.setContentText(text).setProgress(100, percent, preparing).build()
        return ForegroundInfo(2001, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
    }
}
