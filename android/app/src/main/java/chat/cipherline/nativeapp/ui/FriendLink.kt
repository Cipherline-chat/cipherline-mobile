package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/**
 * A friend's profile-share link (`https://cipherline.chat/ref/<CODE>`, `cipherline://ref/<CODE>`) opened while SIGNED IN:
 * it names a person, so we look them up (`GET /v1/friends/by-link/<CODE>`) and open their ordinary profile, whose
 * friend button does the rest. Signed out, the same link still pre-fills sign-up (Attribution.fromLink) — untouched.
 */
object FriendLink {
    const val NO_MATCH = "That link doesn’t match an account."

    sealed class Outcome {
        /** Open this user's profile (also your own: the profile page shows Edit profile for you). */
        data class Open(val userId: String, val isSelf: Boolean) : Outcome()
        /** 404, malformed, endpoint missing on an older API, offline: one gentle line for all of them. */
        object NoMatch : Outcome()
    }

    private val userIdRe = Regex("\"user_id\"\\s*:\\s*\"([^\"\\\\]+)\"")
    private val isSelfRe = Regex("\"is_self\"\\s*:\\s*true")

    /** Pure (unit-tested; no org.json, which is stubbed on the JVM): the API reply body (null = the call failed) → what to do. */
    fun outcome(reply: String?): Outcome {
        val body = reply?.trim().orEmpty()
        if (!body.startsWith("{")) return Outcome.NoMatch
        val id = userIdRe.find(body)?.groupValues?.get(1)?.takeIf { it.isNotBlank() } ?: return Outcome.NoMatch
        return Outcome.Open(id, isSelfRe.containsMatchIn(body))
    }

    /** The referral code inside a link, or null when [text] isn't a referral link. Uses the core's strict parser. */
    fun codeOf(text: String): String? = uniffi.cl_ffi.parseAttribution(text)?.takeIf { it.kind == "ref" }?.code

    suspend fun lookup(code: String): Outcome = withContext(Dispatchers.IO) {
        outcome(runCatching { Core.engine.apiJson("GET", "/friends/by-link/" + android.net.Uri.encode(code), null) }.getOrNull())
    }

    /** Look the code up and open the profile; false when nothing matched (the caller says so). */
    suspend fun openProfile(code: String): Boolean = when (val o = lookup(code)) {
        is Outcome.Open -> { ProfileNav.open(o.userId); true }
        Outcome.NoMatch -> false
    }
}
