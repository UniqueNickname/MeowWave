package app.meowwave.client

import android.content.Context
import androidx.work.Constraints
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequest
import androidx.work.PeriodicWorkRequest
import androidx.work.WorkManager
import androidx.work.BackoffPolicy
import androidx.work.Data
import java.util.concurrent.TimeUnit

/** Native scheduling survives Activity/process death; inputs contain only
 * verified logical profile identifiers, never paths, credentials or URLs. */
internal object DownloadScheduler {
    const val MANUAL = "manual-download"
    private fun name(profile: PlaybackProfile) =
        "meowwave-download-${canonicalUuid(profile.server)}-${canonicalUuid(profile.account)}"
    private val constraints = Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED)
        .setRequiresStorageNotLow(true).build()
    private fun input(profile: PlaybackProfile, pending: Boolean = false)=Data.Builder()
        .putString("server",profile.server).putString("account",profile.account).putBoolean("pending",pending).build()
    fun activate(context: Context, profile: PlaybackProfile) {
        val manager=WorkManager.getInstance(context.applicationContext)
        manager.enqueueUniquePeriodicWork(name(profile)+"-periodic",ExistingPeriodicWorkPolicy.UPDATE,
            PeriodicWorkRequest.Builder(DownloadWorker::class.java,15,TimeUnit.MINUTES)
                .setInputData(input(profile)).setConstraints(constraints).build())
        manager.enqueueUniquePeriodicWork(name(profile)+"-maintenance",ExistingPeriodicWorkPolicy.UPDATE,
            PeriodicWorkRequest.Builder(DownloadWorker::class.java,12,TimeUnit.HOURS)
                .setInputData(Data.Builder().putString("server",profile.server).putString("account",profile.account)
                    .putBoolean("maintenance",true).build()).build())
        kick(context,profile)
    }
    fun kick(context: Context, profile: PlaybackProfile, follow: Boolean = false, delaySeconds: Long = 0, manual: Boolean = false) {
        val request=OneTimeWorkRequest.Builder(DownloadWorker::class.java).setInputData(input(profile)).setConstraints(constraints)
            .apply { if(manual) addTag(MANUAL) }
            .setInitialDelay(delaySeconds,TimeUnit.SECONDS).setBackoffCriteria(BackoffPolicy.EXPONENTIAL,30,TimeUnit.SECONDS).build()
        WorkManager.getInstance(context.applicationContext).enqueueUniqueWork(name(profile),
            if(follow)ExistingWorkPolicy.APPEND_OR_REPLACE else ExistingWorkPolicy.KEEP,request)
    }
    // SQLite defers unavailable files for up to a minute. Keep the immediate queue free.
    fun waitForStorage(context:Context,profile:PlaybackProfile,follow:Boolean){
        val request=OneTimeWorkRequest.Builder(DownloadWorker::class.java).setInputData(input(profile,true))
            .setConstraints(constraints).setInitialDelay(60,TimeUnit.SECONDS).build()
        WorkManager.getInstance(context.applicationContext).enqueueUniqueWork(name(profile)+"-pending",
            if(follow)ExistingWorkPolicy.APPEND_OR_REPLACE else ExistingWorkPolicy.KEEP,request)
    }
    fun waitForWifi(context:Context,profile:PlaybackProfile){
        val wifi=Constraints.Builder().setRequiredNetworkType(NetworkType.UNMETERED).setRequiresStorageNotLow(true).build()
        val request=OneTimeWorkRequest.Builder(DownloadWorker::class.java).setInputData(input(profile)).setConstraints(wifi).build()
        WorkManager.getInstance(context.applicationContext).enqueueUniqueWork(name(profile)+"-wifi",ExistingWorkPolicy.KEEP,request)
    }
    fun cancel(context:Context,profile:PlaybackProfile){
        WorkManager.getInstance(context.applicationContext).apply{
            cancelUniqueWork(name(profile)+"-pending")
            cancelUniqueWork(name(profile));cancelUniqueWork(name(profile)+"-periodic");cancelUniqueWork(name(profile)+"-maintenance");cancelUniqueWork(name(profile)+"-wifi")
        }
    }
}
