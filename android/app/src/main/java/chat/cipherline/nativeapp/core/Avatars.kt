package chat.cipherline.nativeapp.core

import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap

/**
 * Profile pictures for ClAvatar (desktop `useEncryptedAvatar`): the core fetches and decrypts on
 * this device; decoded images are kept in memory for the session. `generation` bumps when the
 * friends list changes (someone may have a new picture), and avatars re-read without flicker.
 */
object Avatars {
    /** Bounded (perf-1): 24 MiB (~96 avatars at 256 px) on a normal phone, 40 % of that on a low-end one. An evicted picture is simply loaded again. */
    private val images = BoundedImages(DeviceClass.cacheBytes(24 * 1024 * 1024))
    /** The avatar id each decoded image (or "none") was made from. */
    private val madeFrom = ConcurrentHashMap<String, String>()
    val generation = MutableStateFlow(0)
    @OptIn(kotlinx.coroutines.ExperimentalCoroutinesApi::class)
    private val decodeLane = Dispatchers.IO.limitedParallelism(3)

    /** Group photos: conversation id -> avatar attachment id (from `GET /conversations`); keyed the same as a user's picture so every `ClAvatar(conversation.id, …)` just works. */
    private val groupIds = ConcurrentHashMap<String, String>()

    private val soonScope = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + Dispatchers.IO)
    private val lastGroupsAt = java.util.concurrent.atomic.AtomicLong(-GROUPS_MIN_GAP_MS)
    private val soonPending = java.util.concurrent.atomic.AtomicBoolean(false)
    private const val GROUPS_MIN_GAP_MS = 5_000L

    /**
     * [refreshGroups] for the "conversations changed" EVENT path (perf-1): at most one request per 5 s, always ending on the latest state
     * (a leading run when it has been quiet, otherwise one trailing run). Every incoming message emits ConversationsChanged, and each used
     * to cost a `GET /conversations` (the whole list) from a screen that is usually covered by the open chat. A changed group photo is
     * still picked up within 5 s. Returns at once, so the event collector never waits on the network.
     */
    fun refreshGroupsSoon() {
        val wait = lastGroupsAt.get() + GROUPS_MIN_GAP_MS - android.os.SystemClock.elapsedRealtime()
        if (wait <= 0) { soonScope.launch { refreshGroups() }; return }
        if (soonPending.compareAndSet(false, true)) soonScope.launch { kotlinx.coroutines.delay(wait); soonPending.set(false); refreshGroups() }
    }

    /** Re-read every group's photo id (cheap: one list request). Call on start and when conversations change. */
    suspend fun refreshGroups() = withContext(Dispatchers.IO) {
        lastGroupsAt.set(android.os.SystemClock.elapsedRealtime())
        val raw = runCatching { Core.engine.apiJson("GET", "/conversations", null) }.getOrNull() ?: return@withContext
        val arr = runCatching { org.json.JSONArray(raw) }.getOrNull() ?: runCatching { org.json.JSONObject(raw).optJSONArray("conversations") }.getOrNull() ?: return@withContext
        var changed = false
        for (i in 0 until arr.length()) {
            val o = arr.optJSONObject(i) ?: continue
            if (o.optString("type") != "group") continue
            val id = o.optString("conversation_id").ifBlank { o.optString("id") }
            val av = o.optString("avatar_url", o.optString("avatar_attachment")).takeIf { it.isNotBlank() && it != "null" } ?: ""
            if (id.isNotBlank() && groupIds.put(id, av) != av) changed = true
        }
        if (changed) generation.value++
    }

    /** Sign-out / account switch: nothing decoded for the previous account stays. */
    fun clear() { images.clear(); madeFrom.clear(); groupIds.clear(); chat.cipherline.nativeapp.design.AnimatedMedia.clear(); generation.value++ }

    private val AVATAR_PX get() = DeviceClass.pick(256, 192)

    fun cached(userId: String): ImageBitmap? = images[userId]

    // ---- speed round (lane C twin): encrypted avatar thumbnails, read in BATCHES ---------------------------------------------------------------
    // Every avatar view used to ask the core "which picture is this person's?" one call at a time, then fetch + decrypt + decode the whole upload.
    // Now the requests of a few milliseconds are ONE `avatarThumbs` call that answers "which picture" AND hands back the stored thumbnail when there
    // is one; only a person with no stored thumbnail goes on to fetch the picture (and then stores one). Animated pictures never get a thumbnail.
    private class Req(val userId: String, val out: kotlinx.coroutines.CompletableDeferred<uniffi.cl_ffi.AvatarThumbFfi?>)
    private val reqs = kotlinx.coroutines.channels.Channel<Req>(kotlinx.coroutines.channels.Channel.UNLIMITED)
    private val batcher = kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + Dispatchers.IO).launch {
        while (true) {
            val first = reqs.receive()
            kotlinx.coroutines.delay(5)   // let the rest of a list's avatars arrive
            val batch = ArrayList<Req>(32).apply { add(first); while (size < 64) add(reqs.tryReceive().getOrNull() ?: break) }
            val ids = batch.map { it.userId }.distinct()
            val got = runCatching { Core.engine.avatarThumbs(ids, THUMB_PX.toUInt()) }.getOrNull()?.associateBy { it.userId }
            for (r in batch) r.out.complete(got?.get(r.userId))
        }
    }
    private const val THUMB_PX = 256

    /** Warm launch: decode the stored thumbnails of [userIds] into the memory cache, in one core call; those with none are left to [load]. */
    fun seed(userIds: List<String>) {
        val ids = userIds.filter { it.isNotEmpty() && images[it] == null && groupIds[it] == null }.distinct()
        if (ids.isEmpty()) return
        val got = runCatching { Core.engine.avatarThumbs(ids, THUMB_PX.toUInt()) }.getOrNull() ?: return
        for (a in got) {
            val id = a.avatarId ?: continue
            val t = a.thumb ?: continue
            val bmp = ImageGuard.decode(t, AVATAR_PX) ?: continue
            images[a.userId] = bmp.asImageBitmap(); madeFrom[a.userId] = id
        }
    }

    suspend fun load(userId: String): ImageBitmap? = withContext(Dispatchers.IO) {
        if (userId.isEmpty()) return@withContext null
        val group = groupIds[userId]
        // A person's picture id (+ their stored thumbnail) from the batched read; a group's id is already known.
        val info: uniffi.cl_ffi.AvatarThumbFfi? = if (group != null) null else if (images[userId] != null && madeFrom[userId] != null) null else {
            val d = kotlinx.coroutines.CompletableDeferred<uniffi.cl_ffi.AvatarThumbFfi?>(); reqs.trySend(Req(userId, d)); d.await()
        }
        val current = group ?: (if (info != null) info.avatarId ?: "" else runCatching { Core.engine.avatarId(userId) }.getOrNull() ?: "")
        // Unchanged since last time: keep what we have (presence events re-run this often).
        val animKey = "avatar:$userId"
        val have = images[userId]
        if (madeFrom[userId] == current && !chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(animKey) && (have != null || current.isEmpty())) return@withContext have
        if (current.isEmpty()) {
            images.remove(userId); madeFrom[userId] = ""
            return@withContext null
        }
        // The stored thumbnail of exactly this picture: draw from it, never fetch the upload.
        val thumb = info?.thumb
        if (thumb != null && !chat.cipherline.nativeapp.design.AnimatedMedia.needsBytes(animKey)) {
            val tb = withContext(decodeLane) { ImageGuard.decode(thumb, AVATAR_PX) }
            if (tb != null) return@withContext tb.asImageBitmap().also { images[userId] = it; madeFrom[userId] = current }
        }
        val bytes = (if (group != null) runCatching { Core.engine.profileImage(group) }.getOrNull() else runCatching { Core.engine.avatar(userId, true) }.getOrNull()) ?: return@withContext have
        // An animated picture (GIF / animated WebP / APNG) keeps its bytes for ClAvatar to play; `bmp` below is its first frame.
        val animated = chat.cipherline.nativeapp.design.AnimatedMedia.offer(animKey, bytes)
        // Avatars are drawn at most ~72 dp: decode near 256 px (192 on a low-end phone), not the full upload (and never an absurd one: ImageGuard).
        // ui-4: at most 3 decodes at a time (a long member list opening asked for dozens at once, all on the 64-thread IO pool).
        val bmp = withContext(decodeLane) { ImageGuard.decode(bytes, AVATAR_PX) ?: chat.cipherline.nativeapp.design.AnimatedMedia.firstFrame(bytes, AVATAR_PX) }
            ?: return@withContext null
        // Keep a downsample (a still picture of a person) so the next launch reads it from the encrypted thumbnail store.
        if (!animated && group == null) Thumbs.encode(bmp, THUMB_PX)?.let { runCatching { Core.engine.avatarThumbPut(current, THUMB_PX.toUInt(), it) } }
        bmp.asImageBitmap().also { images[userId] = it; madeFrom[userId] = current }
    }

    fun invalidate() { generation.value++ }
}
