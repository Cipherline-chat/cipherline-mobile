package chat.cipherline.nativeapp.ui

import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.ListeningFfi

/**
 * "Listening to <track>" / "Watching <title>" from a friend (desktop `utils/integrations/listening.ts`):
 * DISPLAY ONLY. The record store now lives in the core (`cl_sync::friend_activity`: the
 * `GET /friends/listening` seed on every socket open, the `friend:listening` / `friend:watching`
 * events, expiry at `ends_at`, untrusted-wire cleaning); this object mirrors it for Compose and
 * re-reads it whenever the core says `friend_activity:changed`.
 */
data class Activity(val kind: String, val source: String, val track: String, val artist: String, val endsAt: Long, val ffi: ListeningFfi) {
    val label get() = ffi.label
    val line get() = ffi.line
    /** Desktop `listeningDetail`. */
    val detail: String get() = ffi.detail
}

object FriendActivity {
    private val all = MutableStateFlow<Map<String, Activity>>(emptyMap())
    /** Bumps whenever the core's activity (listening store or the Recent timeline) changed. */
    val version = MutableStateFlow(0)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var watcher: Job? = null

    private fun wrap(l: ListeningFfi) = Activity(l.kind, l.source, l.track, l.artist, l.endsAtMs, l)

    fun get(userId: String?): Activity? {
        val a = all.value[userId ?: return null] ?: return null
        return if (a.endsAt > System.currentTimeMillis()) a else null
    }
    @Composable fun observe(userId: String?): Activity? {
        val m by all.collectAsState()
        val a = m[userId ?: return null] ?: return null
        return if (a.endsAt > System.currentTimeMillis()) a else null
    }

    suspend fun refresh() {
        val list = withContext(Dispatchers.IO) { runCatching { Core.engine.listeningAll() }.getOrDefault(emptyList()) }
        all.value = list.associate { it.userId to wrap(it) }
        version.value++
    }

    /** Kept for callers from before the core owned the store: the core now seeds and handles events. */
    @Suppress("UNUSED_PARAMETER") fun onEvent(name: String, data: JSONObject) {}

    /** Start mirroring the core (idempotent; called when the signed-in shell opens). */
    suspend fun seed() {
        if (watcher?.isActive != true) {
            watcher = scope.launch {
                Core.events.collect { e -> if (e is EngineEventFfi.Live && e.name == "friend_activity:changed") refresh() }
            }
        }
        refresh()
    }
}
