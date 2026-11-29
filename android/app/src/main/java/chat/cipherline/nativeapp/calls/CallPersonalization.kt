package chat.cipherline.nativeapp.calls

import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.ui.graphics.Color
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import kotlin.math.pow

/**
 * THE call-personalization store (desktop `callPersonalizationStore.ts` + `callPersonalizationStyle.ts` +
 * `CallPersonalizationHost`). One cache, one fetch path, used by every call surface (tiles, speaking avatars in
 * rosters / voice rows / overlay, entrance sounds, the Settings card).
 *
 *  - Reads: ids asked for inside the same ~60 ms window go out as ONE `GET /v1/personalization?ids=` (<= 50 each);
 *    an entry is fresh for 5 minutes; all-default entries are cached too (a 30-row roster is one request).
 *  - Reads in a composable subscribe to changes (snapshot state), so a tile re-draws when its person's colour lands.
 *  - Own saves are optimistic, merged while the user keeps tapping, spaced >= 2.1 s apart (the route allows 5 / 10 s),
 *    and rolled back (with the error rethrown) on failure.
 *  - Everything here is cosmetic: every read failure is silent and falls back to the stock ring.
 * The server holds only `#rrggbb` and a sound id; never audio.
 */
object CallPersonalization {
    data class Entry(val ring: String? = null, val sound: String? = null)

    const val DEFAULT_RING = "#22c55e"
    const val RING_MIN_LUMINANCE = 0.15
    /** The server floor (call-personalization.rules.ts), a little lower so a colour the picker offers is never refused. */
    const val RING_SERVER_MIN_LUMINANCE = 0.12
    const val CACHE_TTL_MS = 5 * 60_000L
    private const val BATCH_WINDOW_MS = 60L
    private const val MAX_IDS = 50
    private const val SAVE_SETTLE_MS = 500L
    private const val SAVE_MIN_GAP_MS = 2_100L
    private val HEX = Regex("^#[0-9a-f]{6}$")
    private val UUID = Regex("^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$", RegexOption.IGNORE_CASE)

    /** Desktop RING_PRESETS. */
    val PRESETS = listOf("Lume" to "#25e0c8", "Green" to "#4ade80", "Glow" to "#ffc94d", "Flash" to "#ff6b5e", "Rose" to "#ff5c7a", "Mist" to "#a7b3d4", "White" to "#f4f7ff")

    private val entries = mutableStateMapOf<String, Entry>()
    private val fetchedAt = HashMap<String, Long>()
    private val queued = LinkedHashSet<String>()
    private val inFlight = HashSet<String>()
    private var flushJob: Job? = null
    private val scope = CoroutineScope(Dispatchers.Default)
    private var now: () -> Long = { System.currentTimeMillis() }

    // ── pure helpers (desktop callPersonalizationStyle) ─────────────────────────────────────────────
    fun isRingHex(v: String?) = v != null && HEX.matches(v)
    private fun ch(hex: String, i: Int) = hex.substring(i, i + 2).toInt(16)
    fun luminance(hex: String): Double {
        fun lin(i: Int): Double { val c = ch(hex, i) / 255.0; return if (c <= 0.03928) c / 12.92 else ((c + 0.055) / 1.055).pow(2.4) }
        return 0.2126 * lin(1) + 0.7152 * lin(3) + 0.0722 * lin(5)
    }
    fun isReadable(hex: String) = isRingHex(hex) && luminance(hex) >= RING_MIN_LUMINANCE
    fun toColor(hex: String) = Color(android.graphics.Color.parseColor(hex))

    /** null / malformed -> the stock green; too dark (stale data, a modified client) -> lifted towards white until readable. */
    fun resolve(hex: String?): Color {
        if (!isRingHex(hex)) return toColor(DEFAULT_RING)
        var h = hex!!
        if (luminance(h) < RING_MIN_LUMINANCE) {
            var t = 0.05
            while (t < 1.0) {
                val m = { i: Int -> Math.round(ch(hex, i) + (255 - ch(hex, i)) * t).toInt() }
                val c = "#%02x%02x%02x".format(m(1), m(3), m(5))
                if (luminance(c) >= RING_MIN_LUMINANCE) { h = c; break }
                t += 0.05
            }
            if (luminance(h) < RING_MIN_LUMINANCE) h = "#ffffff"
        }
        return toColor(h)
    }

    /** Whatever a server (or another build) sent -> a value safe to render. */
    internal fun sanitize(o: JSONObject?): Entry {
        if (o == null) return Entry()
        val ring = o.optString("ring_color", "").takeIf { isRingHex(it) }
        val sound = o.optString("entrance_sound", "").takeIf { EntranceSounds.isValue(it) }
        return Entry(ring, sound)
    }

    // ── reads ────────────────────────────────────────────────────────────────────────────────────────
    fun entry(userId: String): Entry = entries[userId] ?: Entry()
    /** The colour [userId] chose, or null for the default ring. Reading it in a composable subscribes to changes. */
    fun ringFor(userId: String): Color? = entries[userId]?.ring?.let { resolve(it) }
    /** The colour to DRAW for [userId]: their choice (lifted if too dark) or the stock green. Subscribes when read in a composable. */
    fun ringColor(userId: String): Color = resolve(entries[userId]?.ring)

    private fun fresh(id: String, maxAge: Long) = fetchedAt[id]?.let { now() - it < maxAge } == true

    /** Ask for these people's cosmetics (a no-op for fresh / in-flight / malformed ids). Batched; read the store afterwards. */
    fun request(ids: Collection<String>, maxAgeMs: Long = CACHE_TTL_MS) {
        synchronized(this) {
            for (id in ids) if (UUID.matches(id) && id !in inFlight && !fresh(id, maxAgeMs)) queued.add(id)
            if (queued.isNotEmpty() && flushJob?.isActive != true) flushJob = scope.launch { delay(BATCH_WINDOW_MS); flush() }
        }
    }

    private suspend fun flush() {
        val ids: List<String>
        synchronized(this) { ids = queued.toList(); queued.clear(); inFlight.addAll(ids) }
        for (chunk in ids.chunked(MAX_IDS)) {
            val res = runCatching { fetch(chunk) }.getOrNull()
            synchronized(this) {
                if (res != null) {
                    val at = now()
                    for (id in chunk) { entries[id] = sanitize(res.optJSONObject(id)); fetchedAt[id] = at }
                }
                inFlight.removeAll(chunk.toSet())
            }
        }
    }

    private suspend fun fetch(ids: List<String>): JSONObject {
        val raw = withContext(Dispatchers.IO) { Core.engine.apiJson("GET", "/personalization?ids=" + ids.joinToString(","), null) }
        return JSONObject(raw)
    }

    /**
     * One person's CURRENT cosmetics for the entrance sound (a joiner may have just changed theirs). A failure THROWS
     * instead of returning the cached default, so the caller can tell "no sound" (silence) from "could not find out".
     */
    suspend fun readStrict(userId: String, maxAgeMs: Long = 30_000L): Entry {
        if (!UUID.matches(userId)) return entry(userId)
        if (!fresh(userId, maxAgeMs)) {
            val res = fetch(listOf(userId))
            synchronized(this) { entries[userId] = sanitize(res.optJSONObject(userId)); fetchedAt[userId] = now() }
        }
        return entry(userId)
    }

    /** Keep the room's rings current: ask about whoever shows up. */
    fun watch(room: CallRoom, scope: CoroutineScope): Job = scope.launch {
        room.tiles.collect { tiles -> request(tiles.map { it.identity }.filter { it.isNotEmpty() }) }
    }

    /** A cosmetics event / profile change for this person: re-read next time they are shown. */
    fun invalidate(userId: String) { synchronized(this) { fetchedAt.remove(userId) } }

    fun clear() { synchronized(this) { entries.clear(); fetchedAt.clear(); queued.clear(); inFlight.clear(); pending = null } }

    // ── own saves ────────────────────────────────────────────────────────────────────────────────────
    /** Own values, applied locally (after a save, or the settings read). */
    fun setOwn(userId: String, ring: String? = entry(userId).ring, sound: String? = entry(userId).sound) {
        synchronized(this) { entries[userId] = Entry(ring, sound); fetchedAt[userId] = now() }
    }

    private class Pending(val userId: String, val patch: JSONObject, var before: Entry, val waiters: MutableList<CompletableDeferred<Unit>>)
    private var pending: Pending? = null
    private var saving = false
    private var lastSaveAt = Long.MIN_VALUE / 2
    private var saveJob: Job? = null

    /** Optimistic: the pick shows at once; the network follows once tapping stops, merged into one PATCH. Throws on failure (value restored). */
    suspend fun saveOwn(userId: String, ring: Any? = KEEP, sound: Any? = KEEP) {
        val done = CompletableDeferred<Unit>()
        synchronized(this) {
            val before = pending?.before ?: entry(userId)
            val cur = entry(userId)
            var r = cur.ring; var s = cur.sound
            val patch = JSONObject()
            if (ring !== KEEP) { patch.put("ring_color", ring ?: JSONObject.NULL); r = ring as String? }
            if (sound !== KEEP) { patch.put("entrance_sound", sound ?: JSONObject.NULL); s = sound as String? }
            entries[userId] = Entry(r, s)
            val p = pending
            if (p != null) { patch.keys().forEach { k -> p.patch.put(k, patch.get(k)) }; p.waiters.add(done) }
            else pending = Pending(userId, patch, before, mutableListOf(done))
            armSave()
        }
        done.await()
    }
    val KEEP = Any()

    private fun armSave() {
        saveJob?.cancel(); saveJob = null
        if (saving) return
        val wait = maxOf(SAVE_SETTLE_MS, lastSaveAt + SAVE_MIN_GAP_MS - now())
        saveJob = scope.launch { delay(wait); send() }
    }

    private suspend fun send() {
        val job: Pending
        synchronized(this) { job = pending ?: return; pending = null; saving = true; lastSaveAt = now() }
        try {
            val raw = withContext(Dispatchers.IO) { Core.engine.apiJson("PATCH", "/me/personalization", job.patch.toString()) }
            val saved = runCatching { sanitize(JSONObject(raw)) }.getOrNull()
            synchronized(this) { if (pending == null && saved != null) { entries[job.userId] = saved; fetchedAt[job.userId] = now() } }
            job.waiters.forEach { it.complete(Unit) }
        } catch (e: Exception) {
            synchronized(this) {
                val next = pending
                if (next != null) next.before = job.before else { entries[job.userId] = job.before; fetchedAt[job.userId] = now() }
            }
            job.waiters.forEach { it.completeExceptionally(e) }
        } finally {
            val again = synchronized(this) { saving = false; pending != null }
            if (again) synchronized(this) { armSave() }
        }
    }
}
