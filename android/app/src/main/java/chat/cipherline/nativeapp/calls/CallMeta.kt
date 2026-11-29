package chat.cipherline.nativeapp.calls

import org.json.JSONArray
import org.json.JSONObject

/**
 * LiveKit participant-metadata contract, ported 1:1 from desktop (utils/participantMetadata.ts +
 * utils/screenShareViewers.ts). ONE JSON blob per participant, shared by several writers
 * (the client itself, the API moderation endpoint), and `setMetadata` replaces it wholesale — so
 * every write here is a read-modify-write over the whole blob and leaves keys it does not own alone.
 *
 *  - `deafened`                 self-deafen (client writes)
 *  - `server_deafened`, `server_muted_audio`, `server_muted_video`, `server_muted_screenshare`
 *                               moderator state (API writes; authoritative, read only here)
 *  - `can_render_annotations`   false = this participant cannot see strokes drawn on THEIR OWN share.
 *                               Absent = true. This app stamps true since lane annotation (it renders them).
 *  - `watching_shares`          identities whose screen share this participant clicked Watch on
 *  - `avatar_url`               profile picture id (desktop writes its own; we mirror that)
 *  - `share_audio_mixed`        true while THIS phone's live share carries its sound MIXED into the microphone track (the
 *                               fallback when the share-audio helper connection is not available). Viewers on phones then
 *                               start watching that share on their own: Watch cannot gate sound that is in the voice.
 *                               Written by phones only; desktop ignores the key.
 */
data class CallMeta(
    val deafened: Boolean = false,
    val serverMutedAudio: Boolean = false,
    val serverMutedVideo: Boolean = false,
    val serverMutedScreenShare: Boolean = false,
    val serverDeafened: Boolean = false,
    val canRenderAnnotations: Boolean = true,
    val watching: List<String> = emptyList(),
    val avatarUrl: String? = null,
    val shareAudioMixed: Boolean = false,
) {
    val moderated get() = serverMutedAudio || serverMutedVideo || serverMutedScreenShare || serverDeafened

    companion object {
        const val WATCHING_KEY = "watching_shares"
        const val SHARE_AUDIO_MIXED_KEY = "share_audio_mixed"
        val EMPTY = CallMeta()

        /** Total and defensive: other clients (and the API) write this string; anything odd degrades to "nothing set". */
        fun parse(raw: String?): CallMeta {
            if (raw.isNullOrEmpty()) return EMPTY
            return try {
                val o = JSONObject(raw)
                val watching = mutableListOf<String>()
                o.optJSONArray(WATCHING_KEY)?.let { a ->
                    for (i in 0 until a.length()) (a.opt(i) as? String)?.takeIf { it.isNotEmpty() && it !in watching }?.let(watching::add)
                }
                CallMeta(
                    deafened = o.opt("deafened") == true,
                    serverMutedAudio = o.opt("server_muted_audio") == true,
                    serverMutedVideo = o.opt("server_muted_video") == true,
                    serverMutedScreenShare = o.opt("server_muted_screenshare") == true,
                    serverDeafened = o.opt("server_deafened") == true,
                    canRenderAnnotations = o.opt("can_render_annotations") != false,
                    watching = watching,
                    avatarUrl = (o.opt("avatar_url") as? String)?.takeIf { it.isNotEmpty() },
                    shareAudioMixed = o.opt(SHARE_AUDIO_MIXED_KEY) == true,
                )
            } catch (_: Exception) { EMPTY }
        }

        /**
         * The blob to publish for our own state, merged over [current] (everything we do not own —
         * `server_*`, anything a newer client adds — is kept). Null = already right (stops the
         * publish → echo → publish loop, exactly like desktop's writeWatchedShares).
         *
         * Matches desktop's shapes: `deafened` is written as a plain boolean both ways; the watch
         * key is DELETED when empty (a participant that never watched publishes no extra bytes);
         * `can_render_annotations:true` (lane annotation; it was false before phones could render strokes).
         */
        fun merged(current: String?, deafened: Boolean, watching: Collection<String>, avatarUrl: String?, shareAudioMixed: Boolean = false): String? {
            val obj = try { if (current.isNullOrEmpty()) JSONObject() else JSONObject(current) } catch (_: Exception) { JSONObject() }
            val before = obj.toString()
            obj.put("deafened", deafened)
            // lane annotation: phones now draw strokes back onto their own camera self-view and (with "display over other apps")
            // over their own screen; when that overlay can't show, `cl.annot_ovl` says so per desktop's protocol.
            obj.put("can_render_annotations", true)
            val next = watching.filter { it.isNotEmpty() }.distinct().sorted()
            if (next.isEmpty()) obj.remove(WATCHING_KEY) else obj.put(WATCHING_KEY, JSONArray(next))
            if (!avatarUrl.isNullOrEmpty()) obj.put("avatar_url", avatarUrl)
            if (shareAudioMixed) obj.put(SHARE_AUDIO_MIXED_KEY, true) else obj.remove(SHARE_AUDIO_MIXED_KEY)
            val out = obj.toString()
            return if (out == before) null else out
        }
    }
}

/**
 * Viewer join/leave cues for the SHARER — port of desktop `reduceViewerCues` (screenShareViewers.ts).
 * A silent grace window after a share (re)starts or the connection comes back keeps a reconnect, where
 * every watcher's metadata re-arrives at once, from sounding like N people who all just started
 * watching; one cue per kind per 700 ms keeps a crowd to a single sound.
 */
class ViewerCues {
    private var epoch = ""
    private var viewers: List<String> = emptyList()
    private var stoppedAt = 0L
    private var armedAt = 0L
    private var lastStartAt = 0L
    private var lastStopAt = 0L

    enum class Cue { Start, Stop }

    fun reduce(epochIn: String, viewersIn: Collection<String>, now: Long): List<Cue> {
        if (epochIn.isEmpty()) {
            if (!(epoch.isEmpty() && viewers.isEmpty())) { epoch = ""; viewers = emptyList(); stoppedAt = now; armedAt = 0; lastStartAt = 0; lastStopAt = 0 }
            return emptyList()
        }
        val v = viewersIn.distinct().sorted()
        if (epoch != epochIn && isSidArrival(epoch, epochIn)) epoch = epochIn
        if (epoch != epochIn) {
            val newShare = epoch.isEmpty() && (stoppedAt == 0L || now - stoppedAt >= RESTART_MS)
            epoch = epochIn; viewers = v; stoppedAt = 0; lastStartAt = 0; lastStopAt = 0
            armedAt = if (newShare) now - GRACE_MS else now
            return emptyList()
        }
        val added = v.filter { it !in viewers }
        val removed = viewers.filter { it !in v }
        if (added.isEmpty() && removed.isEmpty()) return emptyList()
        if (now - armedAt < GRACE_MS) { viewers = v; return emptyList() }
        val cues = mutableListOf<Cue>()
        if (added.isNotEmpty() && now - lastStartAt >= COALESCE_MS) { cues += Cue.Start; lastStartAt = now }
        if (removed.isNotEmpty() && now - lastStopAt >= COALESCE_MS) { cues += Cue.Stop; lastStopAt = now }
        viewers = v
        return cues
    }

    companion object {
        const val GRACE_MS = 2500L
        const val RESTART_MS = 10_000L
        const val COALESCE_MS = 700L
        fun isSidArrival(prev: String, next: String): Boolean {
            val p = prev.indexOf(':'); val n = next.indexOf(':')
            if (p < 0 || n < 0) return false
            return prev.substring(0, p) == "pending" && next.substring(0, n) != "pending" && prev.substring(p) == next.substring(n)
        }
    }
}
