package chat.cipherline.nativeapp.calls

import org.json.JSONObject

/**
 * Share audio as a separately gated stream (docs/specs/share-audio-connection.md).
 *
 * A phone sharing its screen WITH audio publishes that audio from a SECOND LiveKit connection whose identity is
 * `<userId>~share-audio` (the SDK feeds every local audio track of one connection from one audio device module, so a
 * separate stream needs a separate connection). The helper is part of the sharer, never a person: viewers hide it
 * everywhere a person is shown or counted and treat its SCREEN_SHARE_AUDIO track as the sharer's share audio, gated
 * by that sharer's Watch.
 */
object ShareAudioHelper {
    const val SUFFIX = "~share-audio"

    fun isHelper(identity: String?): Boolean = identity != null && identity.endsWith(SUFFIX)

    /** The sharer a helper identity belongs to; null for anything that is not a helper. */
    fun owner(identity: String?): String? = if (isHelper(identity)) identity!!.dropLast(SUFFIX.length) else null

    /** The identity a participant's share audio is accounted under: the sharer for a helper, else the identity itself. */
    fun accountId(identity: String): String = owner(identity) ?: identity

    fun helperIdentity(userId: String): String = userId + SUFFIX

    /** What the server returns from `POST /calls/:id/share-audio-token`. Null = unusable (never connect on a guess). */
    data class Grant(val token: String, val url: String, val identity: String)

    /** From the response's fields (pure: tests pass a map, production passes the parsed JSON). */
    fun grantOf(field: (String) -> String?): Grant? {
        val token = field("token")?.takeIf { it.isNotBlank() } ?: return null
        val url = field("livekit_url")?.takeIf { it.isNotBlank() } ?: return null
        val identity = field("identity")?.takeIf { isHelper(it) } ?: return null
        return Grant(token, url, identity)
    }

    /** Outcome of one attempt to put the share audio on its own connection. */
    enum class StartResult { Up, Retry, Mixed }

    /**
     * Whether a refused token request is worth asking again. Only a network error (nothing reached the server) or the server's
     * "you are not listed as sharing yet" (LiveKit lists the screen share a moment after we publish it) is retried. A 404 (route absent
     * or flag off), 429, 5xx, anything else means "not available": stay in mixed mode at once, no retry storm.
     */
    fun tokenFailureIsTransient(network: Boolean, message: String?): Boolean =
        network || (message?.contains("Not sharing a screen in this call") == true)

    fun parseGrant(json: String?): Grant? {
        if (json.isNullOrBlank()) return null
        val o = runCatching { JSONObject(json) }.getOrNull() ?: return null
        return grantOf { k -> o.optString(k).takeIf { it.isNotEmpty() } }
    }
}

/** How a share's audio is sent. */
enum class ShareAudioMode {
    /** No share audio (not asked for, or Android 9 and below). */
    Off,
    /** Today's behaviour: playback capture is mixed into the MICROPHONE track (silent while muted, not Watch-gated). */
    Mixed,
    /** Second connection: its own stream, gated by Watch on the viewer side, independent of the mic. */
    Helper;

    /** Whether the microphone track carries the share's sound in this mode. */
    val micCarriesShareAudio: Boolean get() = this == Mixed

    companion object {
        /** Playback capture needs Android 10. [helperReady] = the server issued a grant AND the helper connection is up. */
        fun choose(withAudio: Boolean, sdkInt: Int, helperReady: Boolean): ShareAudioMode = when {
            !withAudio || sdkInt < 29 -> Off
            helperReady -> Helper
            else -> Mixed
        }
    }
}

/**
 * Fallback when the share-audio helper connection is not available (server flag off, helper failed): the sharer's sound is MIXED into
 * its microphone track, so Watch cannot gate it (it is heard whether or not the share is watched, and it is silent while the sharer is
 * muted). A Watch button on such a share promises control it does not have, so phones start watching it on their own.
 * Pure decisions; `CallRoom.autoWatchMixedShares` carries them out.
 */
object ShareAutoWatch {
    /**
     * Whether to start watching a sharer's share now: it is up, its sharer says the sound is mixed, this viewer is not watching it
     * and did not stop watching it on purpose ([declined]).
     */
    fun shouldAutoWatch(sharerMixed: Boolean, sharing: Boolean, watching: Boolean, declined: Boolean): Boolean =
        sharerMixed && sharing && !watching && !declined

    /** A decline lasts for that share only: forget everyone whose share is gone or is no longer mixed ([live] = sharing AND mixed now). */
    fun keepDeclined(declined: Set<String>, live: Set<String>): Set<String> = declined.intersect(live)
}
