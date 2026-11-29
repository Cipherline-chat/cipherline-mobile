package chat.cipherline.nativeapp.ui

/**
 * URL rules for anything a server or a stranger controls (security review L-8, L-9). Pure Kotlin: no Android types, so it is unit-tested on a plain JVM.
 */
object LinkGuard {
    /** The host part of an http(s)/wss URL, lower-cased, without user-info or port; null when there is none. Also reports user-info. */
    data class Parts(val scheme: String, val host: String, val port: Int?, val hasUserInfo: Boolean)

    fun parts(url: String): Parts? {
        val i = url.indexOf("://")
        if (i <= 0) return null
        val scheme = url.substring(0, i).lowercase()
        var rest = url.substring(i + 3)
        val end = rest.indexOfAny(charArrayOf('/', '?', '#', '\\')).let { if (it < 0) rest.length else it }
        var auth = rest.substring(0, end)
        val at = auth.lastIndexOf('@')
        val hasUser = at >= 0
        if (hasUser) auth = auth.substring(at + 1)
        var port: Int? = null
        val colon = auth.lastIndexOf(':')
        if (colon >= 0 && !auth.endsWith("]")) { port = auth.substring(colon + 1).toIntOrNull() ?: return null; auth = auth.substring(0, colon) }
        val host = auth.trimEnd('.').lowercase()
        if (host.isEmpty()) return null
        return Parts(scheme, host, port, hasUser)
    }

    /** Exact host, or any subdomain of [domain] (dot boundary: `evilyoutube.com` is NOT `youtube.com`). */
    fun hostMatches(host: String, domain: String): Boolean {
        val h = host.trimEnd('.').lowercase(); val d = domain.lowercase()
        return h == d || h.endsWith(".$d")
    }
    fun hostIn(host: String, domains: Collection<String>) = domains.any { hostMatches(host, it) }

    // ── L-9: the YouTube embed's WebView may only navigate inside these (https only). ──
    val YOUTUBE_EMBED_HOSTS = listOf("youtube-nocookie.com", "youtube.com", "ytimg.com", "google.com", "gstatic.com")
    fun youtubeNavigationAllowed(url: String): Boolean = parts(url)?.let { it.scheme == "https" && !it.hasUserInfo && hostIn(it.host, YOUTUBE_EMBED_HOSTS) } == true

    // ── L-9: link text. Bidirectional overrides and zero-width / invisible characters can make a link read as another address. ──
    // The SAME set as the core's `invisible::is_invisible` (core/cl-sync/src/invisible.rs, audit I-14: five drifted copies became one).
    // Code points, not chars: the tag block (U+E0000..E007F) is outside the BMP.
    private fun hiddenCp(cp: Int): Boolean =
        cp < 0x20 || cp in 0x7F..0x9F || cp == 0xAD || cp == 0x34F || cp == 0x61C || cp == 0x115F || cp == 0x1160 || cp in 0x17B4..0x17B5 ||
            cp in 0x180B..0x180E || cp in 0x200B..0x200F || cp in 0x2028..0x202E || cp in 0x2060..0x206F || cp == 0x3164 || cp == 0xFEFF ||
            cp == 0xFFA0 || cp in 0xFFF9..0xFFFB || cp in 0xE0000..0xE007F
    fun hasHidden(s: String): Boolean = s.codePoints().anyMatch { hiddenCp(it) }
    fun stripHidden(s: String): String {
        if (!hasHidden(s)) return s
        val out = StringBuilder(s.length)
        s.codePoints().filter { !hiddenCp(it) }.forEach { out.appendCodePoint(it) }
        return out.toString()
    }

    /** A host that is not plain ASCII, or is already in punycode, can imitate another site: such a link asks before it opens. */
    fun isIdn(host: String) = host.any { it.code > 127 } || host.split('.').any { it.startsWith("xn--") }

    /** The host exactly as the browser will connect to it (punycode), for the confirmation. */
    fun asciiHost(host: String): String = runCatching { java.net.IDN.toASCII(host, java.net.IDN.ALLOW_UNASSIGNED) }.getOrDefault(host)

    /** Should tapping this link show "this goes to <real host>" first? Plain ASCII links open straight away (as on desktop). */
    fun needsConfirm(url: String): Boolean {
        val p = parts(stripHidden(url)) ?: return false
        return hasHidden(url) || isIdn(p.host) || p.hasUserInfo
    }

    // ── L-8: server-controlled URLs ──
    private val UPDATE_HOSTS = listOf("cipherline.chat", "play.google.com", "apps.apple.com", "itunes.apple.com")
    /** `update_url` from `/client-status`: https on cipherline.chat or a store host, else null (the caller falls back to the website). */
    fun updateUrl(url: String?): String? {
        val p = url?.let { parts(it) } ?: return null
        return if (p.scheme == "https" && !p.hasUserInfo && (p.port == null || p.port == 443) && hostIn(p.host, UPDATE_HOSTS)) url else null
    }

    /** A link inside an announcement: https only (never http, never another scheme). */
    fun announcementLink(url: String?): String? = url?.takeIf { parts(it)?.let { p -> p.scheme == "https" && !p.hasUserInfo } == true }

    /** The registrable domain the app's own servers live on, from the configured API address (`api.cipherline.chat` -> `cipherline.chat`). */
    fun baseDomain(apiBase: String): String {
        val h = parts(apiBase)?.host ?: return "cipherline.chat"
        val labels = h.split('.')
        return if (labels.size < 2 || labels.all { it.toIntOrNull() != null }) "cipherline.chat" else labels.takeLast(2).joinToString(".")
    }

    /** The LiveKit address the API hands out: `wss` only, on this deployment's own domain, no user-info, default port. Anything else is refused. */
    fun liveKitUrl(url: String, apiBase: String): Boolean {
        val p = parts(url) ?: return false
        return p.scheme == "wss" && !p.hasUserInfo && (p.port == null || p.port == 443) && hostMatches(p.host, baseDomain(apiBase)) && !url.any { it.isWhitespace() }
    }
}
