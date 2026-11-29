package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.core.PerfMarks
import chat.cipherline.nativeapp.core.Thumbs
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.pointerInput
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import uniffi.cl_ffi.ComposerGatesFfi
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.FileKindFfi
import uniffi.cl_ffi.MessageFfi

/**
 * speed round (Android lane; the twin of iOS `ThreadPrefetch`, desktop's "pane remount is cheap because every per-chat map is seeded from a cache").
 *
 * What a chat's FIRST frame needs, read on a worker BEFORE the page exists: the newest [WINDOW] rows (desktop mounts only the newest 20; the rest of
 * the old 120-row page is read after the slide, see ThreadScreen's growth), the composer gates, can-style, frozen, the saved draft, a channel's
 * permissions and role colours, and the decoded thumbnails of the pictures in those rows. ThreadScreen takes it with [take] (a map lookup, no core
 * call); a miss joins the running read or reads once on a worker ([await]), never on the main thread.
 *
 * Warmed on PRESS-DOWN of a row (the touch itself gives the read a head start of the finger's dwell time, ~80-150 ms) and, for the rows on screen,
 * once Home has been idle. Bounded: [CAPACITY] chats, memory only, nothing on disk (the thumbnails come from the core's encrypted store). A cached chat is
 * dropped when a message / server / friend event touches it, and when its thread closes (the draft changed), so a seed is never older than the
 * last event the process saw.
 */
object ThreadPrefetch {
    /** Desktop's first window: the newest 20 rows. */
    const val WINDOW = 20
    private const val CAPACITY = 12

    class Seed(
        val conversationId: String,
        val serverId: String?,
        val thread: ConversationFfi?,
        val rows: List<MessageFfi>,
        /** The MessagePage that read [rows]: it remembers their stamps, so the first reload is a delta. */
        val page: MessagePage,
        val draft: String,
        val gates: ComposerGatesFfi?,
        val canStyle: Boolean,
        val frozen: Boolean,
        val perms: ULong,
        val colors: ChannelColors?,
    )

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Any()
    private val cache = object : LinkedHashMap<String, Seed>(16, 0.75f, true) { override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Seed>?) = size > CAPACITY }
    private val running = HashMap<String, Job>()
    @Volatile private var watching = false
    /** Last event time per conversation: a read that STARTED before it may be older than the event, so it is used once but not kept. */
    private val touched = java.util.concurrent.ConcurrentHashMap<String, Long>()
    private fun fresh(id: String, startedAt: Long) = touched[id]?.let { it < startedAt } ?: true

    private fun watch() {
        if (watching) return
        synchronized(lock) { if (watching) return; watching = true }
        scope.launch {
            Core.events.collect { e ->
                when (e) {
                    is EngineEventFfi.MessagesChanged -> synchronized(lock) { val now = android.os.SystemClock.elapsedRealtime(); for (id in e.conversationIds) { touched[id] = now; cache.remove(id) } }
                    is EngineEventFfi.ServersChanged -> synchronized(lock) { cache.values.removeAll { it.serverId != null } }
                    is EngineEventFfi.FriendsChanged -> synchronized(lock) { cache.values.removeAll { it.serverId == null } }
                    is EngineEventFfi.SessionEnded -> clear()
                    else -> {}
                }
            }
        }
    }

    fun clear() = synchronized(lock) { cache.clear() }
    fun invalidate(conversationId: String) { synchronized(lock) { cache.remove(conversationId) } }

    /** The seed if one is ready (a lookup; safe on the main thread). */
    fun take(conversationId: String): Seed? = if (forcedMiss) null else synchronized(lock) { cache[conversationId] }

    /** DEV-stack builds only (`setprop log.tag.CLNOWARM DEBUG`): every open is a seed MISS (to test the miss path); `CLSLOWREAD` adds 5 s to a read so the unread-yet state can be looked at. */
    private val forcedMiss: Boolean get() = chat.cipherline.nativeapp.BuildConfig.IS_DEV && chat.cipherline.nativeapp.core.ClLog.isLoggable("CLNOWARM", chat.cipherline.nativeapp.core.ClLog.DEBUG)
    private val slowRead: Boolean get() = chat.cipherline.nativeapp.BuildConfig.IS_DEV && chat.cipherline.nativeapp.core.ClLog.isLoggable("CLSLOWREAD", chat.cipherline.nativeapp.core.ClLog.DEBUG)

    /** Start (or join) the read for a chat; returns at once. [serverId] != null = a server channel (its thread id is its channel id). */
    fun warm(conversationId: String, serverId: String? = null) {
        if (!Core.isOpen || forcedMiss) return
        watch()
        synchronized(lock) {
            if (cache.containsKey(conversationId) || running.containsKey(conversationId)) return
            running[conversationId] = scope.launch {
                try { val t0 = android.os.SystemClock.elapsedRealtime(); val s = read(conversationId, serverId); synchronized(lock) { if (fresh(conversationId, t0)) cache[conversationId] = s }; warmMedia(s.rows) }
                finally { synchronized(lock) { running.remove(conversationId) } }
            }
        }
    }

    /** The seed, waiting for a running read or reading once; call from a worker coroutine. */
    suspend fun await(conversationId: String, serverId: String?): Seed {
        take(conversationId)?.let { return it }
        val job = synchronized(lock) { running[conversationId] }
        if (job != null) { job.join(); take(conversationId)?.let { return it } }
        // (on a worker: the caller is the thread's LaunchedEffect, i.e. the main dispatcher)
        return kotlinx.coroutines.withContext(Dispatchers.IO) {
            val t0 = android.os.SystemClock.elapsedRealtime()
            val s = read(conversationId, serverId)
            synchronized(lock) { if (fresh(conversationId, t0)) cache[conversationId] = s }
            warmMedia(s.rows)
            s
        }
    }

    private fun read(id: String, serverId: String?): Seed {
        val t0 = android.os.SystemClock.elapsedRealtime()
        if (slowRead) Thread.sleep(5000)
        val e = Core.engine
        val page = MessagePage()
        val rows = runCatching { page.read(id, null, WINDOW.toUInt(), emptyList()) }.getOrDefault(emptyList())
        val seed = Seed(
            conversationId = id, serverId = serverId,
            thread = if (serverId != null) runCatching { e.channelThread(serverId, id) }.getOrNull() else null,
            rows = rows, page = page,
            draft = runCatching { e.draftGet(id) }.getOrDefault(""),
            gates = runCatching { e.composerGates(id) }.getOrNull(),
            canStyle = runCatching { e.canStyleMessages(id) }.getOrDefault(false),
            frozen = runCatching { e.dmFrozen(id) }.getOrDefault(false),
            perms = if (serverId != null) runCatching { e.channelPermissions(serverId, id) }.getOrDefault(0uL) else 0uL,
            colors = serverId?.let { s -> runCatching { ChannelColors(e.memberRoleColors(s), e.roleColors(s), e.memberRoleSecondaryColors(s)) }.getOrNull() },
        )
        PerfMarks.after("warm.read", "${rows.size} rows in ${android.os.SystemClock.elapsedRealtime() - t0} ms on the worker")
        return seed
    }

    /**
     * Pictures in the first window, decoded from their stored thumbnails into the in-memory bitmap cache BEFORE the page draws, so the row's first
     * frame is the picture at its final size (ThreadScreen's attachment rows start `Ready` when [MediaMemory] holds the bitmap). A picture with no
     * stored thumbnail is left to its row (fetch + decrypt + [Thumbs.keep]). No network, no decrypt of the picture itself.
     */
    private fun warmMedia(rows: List<MessageFfi>) {
        val density = android.content.res.Resources.getSystem().displayMetrics.density
        val px = Thumbs.inlinePx(density)
        val limit = chat.cipherline.nativeapp.core.LaunchPrefetch.autoDecryptLimit()
        var n = 0
        for (m in rows.asReversed()) {
            val a = m.attachment ?: continue
            if (a.kind !is FileKindFfi.Image || a.state == "uploading" || isGatedSize(a.byteSize, limit)) continue
            if (MediaMemory.bitmaps.get(m.id) != null) continue
            if (++n > 8) break
            Thumbs.image(m.id, px)?.let { MediaMemory.bitmaps.put(m.id, it) }
        }
    }
}

/**
 * Touch-down on a chat row starts its read (the finger's dwell, ~80-150 ms, is the head start). Observes the first press in the INITIAL pass and
 * consumes nothing, so the row's click / long-press / the list's scroll behave exactly as before; a scroll that starts on the row only costs one
 * bounded read the list would have asked for anyway.
 */
fun androidx.compose.ui.Modifier.warmOnPress(conversationId: String, serverId: String? = null): androidx.compose.ui.Modifier =
    this.pointerInput(conversationId, serverId) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial)
            PerfMarks.note("press $conversationId")
            ThreadPrefetch.warm(conversationId, serverId)
        }
    }
