package chat.cipherline.nativeapp.share

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.net.Uri
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.ui.SharePolicy
import chat.cipherline.nativeapp.ui.UploadPrep
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ShareFileFfi
import uniffi.cl_ffi.ShareTargetFfi
import uniffi.cl_ffi.ShareTargetsFfi
import java.io.File

/** What another app handed over (`ACTION_SEND` / `ACTION_SEND_MULTIPLE`), already filtered by [SharePolicy]. */
data class ShareInput(val uris: List<Uri>, val text: String?, val shortcutId: String?, val dropped: Int) {
    companion object {
        /** Null = nothing usable (no granted `content://` file and no text). */
        fun from(context: Context, intent: Intent?): ShareInput? {
            intent ?: return null
            val raw: List<Uri> = when (intent.action) {
                Intent.ACTION_SEND -> listOfNotNull(
                    if (android.os.Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
                    else @Suppress("DEPRECATION") intent.getParcelableExtra(Intent.EXTRA_STREAM),
                )
                Intent.ACTION_SEND_MULTIPLE -> (
                    if (android.os.Build.VERSION.SDK_INT >= 33) intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
                    else @Suppress("DEPRECATION") intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)
                ).orEmpty()
                else -> return null
            }
            // ClipData carries the same URIs with their grants; fall back to it when the extra is missing. NOT for a text share: Chrome
            // (and others) put a preview thumbnail (the page's favicon) in ClipData for the system sheet, which is not what is shared.
            val textShare = intent.type?.startsWith("text/") == true
            val clip = if (textShare) emptyList() else intent.clipData?.let { c -> (0 until c.itemCount).mapNotNull { c.getItemAt(it).uri } }.orEmpty()
            // A-03: cap the count BEFORE the per-URI permission check (a binder call each, here on the main thread): a sender with
            // 100k URIs must not hang the sheet. What is left out is reported as "dropped".
            val (all, over) = SharePolicy.capCount((raw.ifEmpty { clip }).distinct())
            val grants = (intent.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION) != 0
            val uris = all.filter { SharePolicy.accept(context, it, grants) }
            val text = ShareCopy.sharedText(intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString(), intent.getStringExtra(Intent.EXTRA_SUBJECT))
                // A file share whose "text" is only the file's own name / a subject line adds nothing worth sending.
                ?.takeIf { uris.isEmpty() || intent.hasExtra(Intent.EXTRA_TEXT) }
            val shortcut = intent.getStringExtra(androidx.core.content.pm.ShortcutManagerCompat.EXTRA_SHORTCUT_ID)
            if (uris.isEmpty() && text.isNullOrBlank()) return null
            return ShareInput(uris, text, shortcut, all.size - uris.size + over)
        }
    }
}

/** One shared file: what the preview shows, and the app-private copy that is sent. */
class ShareItem(val uri: Uri, var name: String, var size: Long, var mime: String, val thumb: Bitmap?) {
    var copy: File? = null
    /** Set when the location could not be removed from this file (A9): the whole share is held back, nothing is sent. */
    var refusal: String? = null
    val kind get() = ShareCopy.kindOf(mime)
}

/** Where the share sheet is. */
sealed interface ShareGate {
    data object Loading : ShareGate
    data object SignedOut : ShareGate
    data object Storage : ShareGate
    data object Setup : ShareGate
    data object Ready : ShareGate
}

/** One destination's send. */
class Sending(val target: ShareTargetFfi) {
    var ids by mutableStateOf<List<String>>(emptyList())
    var statuses by mutableStateOf<List<String>>(emptyList())
    var reason by mutableStateOf<String?>(null)
    var queueError by mutableStateOf<String?>(null)
    var progress by mutableStateOf<Float?>(null)
}

/**
 * The share sheet's state and work (share-redo). Lives as long as the [ShareActivity]. Everything is sent through the core's normal E2EE
 * paths (`share_queue` → outbox → upload + encrypt); this class only copies the shared files into the app's private storage first.
 */
class ShareController(private val context: Context, val input: ShareInput, private val scope: CoroutineScope) {
    var gate by mutableStateOf<ShareGate>(ShareGate.Loading)
    val items = mutableStateListOf<ShareItem>()
    var itemsLoaded by mutableStateOf(false)
    var prepared by mutableStateOf(false)
    var limitNote by mutableStateOf<String?>(null)
    var upgrade by mutableStateOf(false)
    var message by mutableStateOf(input.text.orEmpty())
    var query by mutableStateOf("")
    var targets by mutableStateOf<ShareTargetsFfi?>(null)
    var refreshing by mutableStateOf(false)
    val picked = mutableStateListOf<ShareTargetFfi>()
    var notice by mutableStateOf<String?>(null)
    val sends = mutableStateListOf<Sending>()
    var sent by mutableStateOf(false)
    private var poll: Job? = null
    private val inDir = File(context.filesDir, "share-in/${java.util.UUID.randomUUID()}")
    private val outDir = File(context.filesDir, "media/outgoing")
    val max: Int = runCatching { uniffi.cl_ffi.shareMaxDestinations().toInt() }.getOrDefault(5)

    val hasFiles get() = input.uris.isNotEmpty()
    val textOnly get() = input.uris.isEmpty()
    /** A shared link can only go where links may be posted (EMBED_LINKS). */
    val hasLink get() = ShareCopy.firstLink(input.text) != null
    val overall get() = ShareCopy.overall(sends.flatMap { it.statuses }, sends.count { it.queueError != null && it.ids.isEmpty() })

    fun start() {
        scope.launch {
            gate = withContext(Dispatchers.IO) { openCore() }
            if (gate != ShareGate.Ready) return@launch
            loadItems()
            reload()
            input.shortcutId?.let { id -> withContext(Dispatchers.IO) { runCatching { Core.engine.shareTarget(id, hasFiles, hasLink) }.getOrNull() }?.let { if (picked.none { p -> p.id == it.id }) picked.add(it) } }
            refreshing = true
            withContext(Dispatchers.IO) { runCatching { Core.engine.shareRefreshTargets(6_000uL) } }
            refreshing = false
            reload()
            recheckLimit()
            withContext(Dispatchers.IO) { runCatching { ShareShortcuts.publish(context) } }
        }
        scope.launch { Core.events.collect { e -> if (e is EngineEventFfi.Media) sends.firstOrNull { e.messageId in it.ids }?.let { s -> s.progress = e.progress } } }
    }

    /** Opens the account database if this process has not yet (a share can be the first thing that starts the app). */
    private fun openCore(): ShareGate {
        if (!Core.isOpen) {
            if (chat.cipherline.nativeapp.core.RnMigration.pending(context)) return ShareGate.Setup
            if (chat.cipherline.nativeapp.ui.StorageGuard.open(context) != null) return ShareGate.Storage
        }
        return runCatching {
            if (!Core.engine.isSignedIn()) return ShareGate.SignedOut
            if (Core.engine.deviceAwaitsApproval()) return ShareGate.Setup
            // The same start the app root does (idempotent): the outbox flush and the server list need a running engine.
            Core.engine.setAttention(false)
            Core.start()
            ShareGate.Ready
        }.getOrDefault(ShareGate.Storage)
    }

    private suspend fun loadItems() {
        val loaded = withContext(Dispatchers.IO) {
            input.uris.mapNotNull { u ->
                runCatching { chat.cipherline.nativeapp.ui.stagedFrom(context, u).let { ShareItem(u, it.name, it.size, it.mime, it.thumb) } }.getOrNull()
            }
        }
        items.addAll(loaded)
        itemsLoaded = true
        if (loaded.size < input.uris.size || input.dropped > 0) notice = "Cipherline couldn’t read ${if (input.uris.size - loaded.size + input.dropped == 1) "one of the files" else "some of the files"}."
        recheckLimit()
        // Copy what can be sent into the app's own storage now: the sender's read grant ends with this screen.
        val perFile = withContext(Dispatchers.IO) {
            inDir.mkdirs()
            val perFile = runCatching { Core.engine.maxUploadBytes().toLong() }.getOrDefault(Long.MAX_VALUE)
            var budget = SharePolicy.MAX_TOTAL_BYTES
            for (it in loaded) {
                if (it.size > perFile) continue
                // A-03: the declared size above is only a hint (the sender controls it); the cap that counts is on the bytes really read.
                val out = File(inDir, java.util.UUID.randomUUID().toString())
                it.copy = try {
                    val n = context.contentResolver.openFileDescriptor(it.uri, "r")?.use { pfd ->
                        if (SharePolicy.opensPrivateFile(context, pfd)) error("not shareable")
                        java.io.FileInputStream(pfd.fileDescriptor).use { i -> out.outputStream().use { o -> SharePolicy.copyCapped(i, o, minOf(perFile, budget)) } }
                    } ?: error("unreadable")
                    if (n < 0) error("over the cap")
                    budget -= n
                    it.size = n
                    // A9: FAIL CLOSED. The core finds the type from the bytes and cleans JPEG / PNG / WebP / GIF / MP4 in place; HEIC / AVIF / TIFF / RAW are transcoded
                    // to a metadata-free JPEG. When neither works the copy is deleted and the share is held back (it is never sent as it is).
                    UploadPrep.prepare(out, it.name, it.mime).let { r -> it.name = r.name; it.mime = r.mime; r.file }
                } catch (e: UploadPrep.Refused) { it.refusal = e.message; null } catch (_: Throwable) { null }
                if (it.copy == null) runCatching { out.delete() }
            }
            perFile
        }
        recheckLimit()
        // A refused file (its location could not be removed) is reported first; otherwise a file that outgrew its cap while copying.
        val refused = loaded.firstOrNull { it.refusal != null }
        if (refused != null) notice = refused.refusal
        else if (limitNote == null && loaded.any { it.copy == null && it.size <= perFile }) notice = "Cipherline couldn’t take some of the files (too large or unreadable)."
        prepared = true
    }

    /** The tier limit (free 100 MB / Pro 2 GB per file), in desktop's words, shown before anyone presses Send. */
    private fun recheckLimit() {
        if (items.isEmpty()) { limitNote = null; return }
        val v = runCatching { uniffi.cl_ffi.filterUploads(items.map { it.name }, items.map { it.size.toULong() }, Core.engine.isPaid()) }.getOrNull() ?: return
        limitNote = v.message
        upgrade = v.upgrade
    }

    suspend fun reload() {
        val q = query
        targets = withContext(Dispatchers.IO) { runCatching { Core.engine.shareTargets(q, hasFiles, hasLink) }.getOrNull() }
    }

    fun toggle(t: ShareTargetFfi) {
        val i = picked.indexOfFirst { it.id == t.id }
        if (i >= 0) { picked.removeAt(i); return }
        if (picked.size >= max) { notice = ShareCopy.tooMany(max); return }
        picked.add(t)
    }

    val canSend get() = gate == ShareGate.Ready && picked.isNotEmpty() && limitNote == null && sends.isEmpty() &&
        (textOnly && message.isNotBlank() || hasFiles && prepared && items.any { it.copy != null } && items.none { it.refusal != null })

    fun send() {
        if (!canSend) return
        val dest = picked.toList()
        sends.clear(); sends.addAll(dest.map { Sending(it) })
        scope.launch { queue(sends.toList()); watch() }
    }

    private suspend fun queue(rows: List<Sending>) {
        val files = items.mapNotNull { i -> i.copy?.let { ShareFileFfi(it.absolutePath, i.name, i.mime, i.size.toULong()) } }
        val text = message.trim().ifEmpty { null }
        val res = withContext(Dispatchers.IO) {
            runCatching { Core.engine.shareQueue(rows.map { it.target.id }, files, text, outDir.absolutePath, false) }
        }
        res.onFailure { e -> rows.forEach { it.queueError = errText(e) } }
        res.onSuccess { list ->
            for (q in list) rows.firstOrNull { it.target.id == q.targetId }?.let { r -> r.ids = q.messageIds; r.queueError = q.error }
        }
        refresh()
    }

    private fun refresh() {
        val all = sends.flatMap { it.ids }
        val st = runCatching { Core.engine.shareStatus(all) }.getOrDefault(emptyList()).associateBy { it.id }
        for (s in sends) {
            s.statuses = s.ids.map { st[it]?.status ?: "pending" }
            s.reason = s.ids.firstNotNullOfOrNull { st[it]?.reason }
        }
    }

    private fun watch() {
        poll?.cancel()
        poll = scope.launch {
            while (isActive) {
                withContext(Dispatchers.IO) { refresh() }
                if (overall == ShareCopy.Overall.Sent) { sent = true; chat.cipherline.nativeapp.share.ShareShortcuts.reported(context); break }
                if (overall == ShareCopy.Overall.SomeFailed && sends.none { s -> s.statuses.any { it == "pending" || it == "retrying" } }) break
                delay(350)
            }
        }
    }

    /** Retry every failed destination: failed messages go back into the outbox; a destination refused before queueing is queued again. */
    fun retryFailed() {
        scope.launch {
            val failedIds = sends.flatMap { s -> s.ids.zip(s.statuses).filter { it.second == "failed" }.map { it.first } }
            if (failedIds.isNotEmpty()) withContext(Dispatchers.IO) { runCatching { Core.engine.shareRetry(failedIds, false) } }
            val refused = sends.filter { it.ids.isEmpty() && it.queueError != null }
            refused.forEach { it.queueError = null }
            if (refused.isNotEmpty()) queue(refused)
            sent = false
            watch()
        }
    }

    /** "Finish in the background": the queued messages keep going in the app's process (a worker keeps it alive until they settle). */
    fun finishInBackground() {
        ShareSendWorker.enqueue(context, sends.flatMap { it.ids })
    }

    /** The app-private copies of the shared files (each destination has its own outgoing copy by now). */
    fun cleanup() {
        poll?.cancel()
        runCatching { inDir.deleteRecursively() }
    }

    private fun errText(e: Throwable): String = chat.cipherline.nativeapp.ui.errText(e)
}
