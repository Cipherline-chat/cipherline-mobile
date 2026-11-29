package chat.cipherline.nativeapp.core

import android.content.Context
import androidx.work.BackoffPolicy
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * wake-cost: a push wake is not allowed to be lost because the process died or the network was down while it ran.
 *
 * There is no client-side "trailing" timer (nothing a timer does survives the OS killing the process, and the server already follows a burst
 * with its own trailing push). What the client owns is the pass itself: [arm] queues a persisted WorkManager job BEFORE the pass starts
 * (30 s from now, network required; at most [WakeRetryPolicy.MAX_ATTEMPTS] runs, [WakeRetryPolicy.HOURLY_RUNS] an hour, none while the app is on screen), [disarm] cancels it when the pass completed. If the process is killed mid-pass, or the pass could not
 * finish (no network, the 9 s FCM window ran out), the job is still queued and runs the pass again as soon as the network is usable: the
 * platform's own guarantee (WorkManager survives process death and reboot; in Doze it runs in the next maintenance window).
 *
 * Not expedited: an expedited CoroutineWorker needs a foreground-service notification before Android 12 and this must stay silent.
 */
object WakeRetry {
    private const val WORK = "cl.wake.guard"
    private const val ARM_DELAY_S = 30L

    /** Queue the guard (replaces a previous one: a burst of wakes keeps ONE guard, 30 s after the newest). */
    fun arm(c: Context) {
        runCatching {
            val req = OneTimeWorkRequestBuilder<WakeRetryWorker>()
                .setInitialDelay(ARM_DELAY_S, TimeUnit.SECONDS)
                .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
                .setBackoffCriteria(BackoffPolicy.EXPONENTIAL, WakeRetryPolicy.BACKOFF_S, TimeUnit.SECONDS)
                .build()
            WorkManager.getInstance(c).enqueueUniqueWork(WORK, ExistingWorkPolicy.REPLACE, req)
        }
    }

    /** The pass completed: nothing to guard. */
    fun disarm(c: Context) { runCatching { WorkManager.getInstance(c).cancelUniqueWork(WORK) } }
}

class WakeRetryWorker(c: Context, p: WorkerParameters) : CoroutineWorker(c, p) {
    override suspend fun doWork(): Result {
        val attempt = runAttemptCount + 1
        val runs = BgLedgerStore.countThisHour(applicationContext, "retry_worker")
        // bg-battery: the app on screen repairs everything itself (socket + foreground sweep); a retry then only burns requests.
        when (WakeRetryPolicy.before(attempt, runs, Push.foreground)) {
            WakeRetryPolicy.Before.SkipForeground -> { BgLedgerStore.note(applicationContext, "retry_skipped_foreground"); return Result.success() }
            WakeRetryPolicy.Before.GiveUp -> { BgLedgerStore.note(applicationContext, "retry_gave_up"); return Result.success() }
            WakeRetryPolicy.Before.Run -> {}
        }
        val t0 = System.currentTimeMillis()
        val complete = withContext(Dispatchers.IO) { Push.handleWake(applicationContext, guarded = false) }
        BgLedgerStore.note(applicationContext, "retry_worker", 1, System.currentTimeMillis() - t0)
        return when (WakeRetryPolicy.after(complete, attempt, runs + 1)) {
            WakeRetryPolicy.After.Retry -> Result.retry()
            WakeRetryPolicy.After.Done -> Result.success()
            WakeRetryPolicy.After.GiveUp -> { BgLedgerStore.note(applicationContext, "retry_gave_up"); Result.success() }
        }
    }
}
