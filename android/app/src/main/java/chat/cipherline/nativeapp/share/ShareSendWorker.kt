package chat.cipherline.nativeapp.share

import android.content.Context
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.OutOfQuotaPolicy
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.delay

/**
 * "Finish in the background" (share-redo): the share sheet closed while its messages were still uploading. The messages are already in
 * the core's outbox (they would go the next time the app runs anyway); this expedited job keeps the process alive and the engine running
 * until each of them is sent or has definitely failed, at most [CAP_MS].
 */
class ShareSendWorker(c: Context, p: WorkerParameters) : CoroutineWorker(c, p) {
    override suspend fun doWork(): Result {
        val ids = inputData.getStringArray(KEY_IDS)?.toList().orEmpty()
        if (ids.isEmpty()) return Result.success()
        return runCatching {
            Core.open(applicationContext)
            if (!Core.engine.isSignedIn()) return Result.success()
            Core.start()
            val until = System.currentTimeMillis() + CAP_MS
            while (System.currentTimeMillis() < until) {
                val st = Core.engine.shareStatus(ids)
                if (st.none { it.status == "pending" || it.status == "retrying" }) break
                delay(1_000)
            }
            ShareShortcuts.reported(applicationContext)
            Result.success()
        }.getOrElse { Result.success() }
    }

    companion object {
        private const val KEY_IDS = "ids"
        private const val CAP_MS = 9 * 60_000L
        fun enqueue(context: Context, ids: List<String>) {
            if (ids.isEmpty()) return
            val req = OneTimeWorkRequestBuilder<ShareSendWorker>()
                .setExpedited(OutOfQuotaPolicy.RUN_AS_NON_EXPEDITED_WORK_REQUEST)
                .setInputData(workDataOf(KEY_IDS to ids.toTypedArray()))
                .build()
            WorkManager.getInstance(context).enqueueUniqueWork("share-send-${ids.first()}", ExistingWorkPolicy.KEEP, req)
        }
    }
}
