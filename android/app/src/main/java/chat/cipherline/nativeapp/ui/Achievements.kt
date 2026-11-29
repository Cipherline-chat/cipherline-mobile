package chat.cipherline.nativeapp.ui

// Desktop `utils/achievements/catalog.ts`: names, descriptions and tiers (ids are mirrored by the
// server's registry). Native shows what the account has UNLOCKED (GET /users/:id/achievements);
// progress is counted on the desktop, so locked rows say how to earn them without a bar.
data class Achievement(val id: String, val name: String, val description: String, val tier: String, val secret: Boolean = false, val starter: Boolean = false)

val ACHIEVEMENTS = listOf(
    Achievement("msgs-10", "Message in a Bottle", "Send 10 messages.", "bronze", starter = true),
    Achievement("voice-10m", "Testing the Waters", "Spend 10 minutes in a call or voice channel.", "bronze", starter = true),
    Achievement("profile-custom", "New Face", "Customize your profile.", "bronze", starter = true),
    Achievement("verify-1", "Handshake", "Verify a safety number with a friend.", "bronze", starter = true),
    Achievement("voice-100h", "Deep Listener", "Spend 100 hours in calls and voice channels.", "bronze"),
    Achievement("voice-500h", "Abyssal Voice", "Spend 500 hours in calls and voice channels.", "silver"),
    Achievement("voice-2000h", "Foghorn", "Spend 2,000 hours in calls and voice channels.", "gold"),
    Achievement("marathon-call", "Marathon", "Stay connected to a single call for 6 hours straight.", "silver"),
    Achievement("host-8", "Full House", "Start a call that reaches 8 or more people at once.", "silver"),
    Achievement("crowd-20", "Packed Hall", "Be in a call with 20 or more people at once.", "gold"),
    Achievement("streak-30", "Regular", "Be active 30 days in a row (a message sent or time in a call).", "bronze"),
    Achievement("streak-100", "Tide Keeper", "Be active 100 days in a row.", "silver"),
    Achievement("streak-365", "Evergreen", "Be active 365 days in a row.", "gold"),
    Achievement("verify-5", "Trust Anchor", "Verify safety numbers with 5 friends.", "bronze"),
    Achievement("verify-15", "Chain of Trust", "Verify safety numbers with 15 friends.", "silver"),
    Achievement("verify-30", "Web of Trust", "Verify safety numbers with 30 friends.", "gold"),
    Achievement("servers-10", "Wanderer", "Send messages in 10 different servers.", "silver"),
    Achievement("msgs-5000", "Wordsmith", "Send 5,000 messages.", "bronze"),
    Achievement("msgs-50000", "Chronicler", "Send 50,000 messages.", "gold"),
    Achievement("eggs-30", "Egg Collector", "Find 30 easter eggs.", "silver"),
    Achievement("eggs-50", "Shell Shocked", "Find 50 easter eggs.", "gold"),
    Achievement("year-1", "Barnacle", "Be a member for one year.", "bronze"),
    Achievement("year-2", "Old Salt", "Be a member for two years.", "gold"),
    Achievement("game-200h", "Main Character", "Play a single game for 200 hours.", "silver"),
    Achievement("games-15", "Variety Pack", "Play 15 different games for at least an hour each.", "bronze"),
    Achievement("night-shift", "Night Shift", "Spend 10 hours in calls between 2 and 5 in the morning.", "silver", secret = true),
    Achievement("echo-chamber", "Echo Chamber", "Spend 3 hours alone in a call.", "bronze", secret = true),
    Achievement("fleet", "Fleet", "Be active on 3 different devices.", "silver", secret = true),
)
fun achievementById(id: String) = ACHIEVEMENTS.firstOrNull { it.id == id }

// Desktop `utils/profileExtras.ts` (client half).
const val MAX_LEVEL = 10
fun pointsForLevel(n: Int) = if (n == 1) 3 else n * n
val SLOT_LEVELS = listOf(3, 6, 10)
fun showcaseSlots(level: Int) = 3 + SLOT_LEVELS.count { level >= it }
val SHOWCASE_BLOCKS = listOf("links", "games", "steam", "achievements", "most_played", "interests")
val BLOCK_LABELS = mapOf("links" to "Links", "games" to "Favorite games", "steam" to "Steam", "achievements" to "Top achievements", "most_played" to "Most played this week", "interests" to "Interests")

/** Desktop `anniversaryYears`: whole years if today is the friendship anniversary, else 0. */
fun anniversaryYears(sinceIso: String?, now: java.time.LocalDate = java.time.LocalDate.now()): Int {
    val d = runCatching { java.time.OffsetDateTime.parse(sinceIso).atZoneSameInstant(java.time.ZoneId.systemDefault()).toLocalDate() }.getOrNull() ?: return 0
    val years = now.year - d.year
    if (years < 1) return 0
    var day = d.dayOfMonth
    if (d.monthValue == 2 && day == 29 && !now.isLeapYear) day = 28
    return if (now.monthValue == d.monthValue && now.dayOfMonth == day) years else 0
}

// Desktop `utils/profileLinks.ts`: platforms, handle rules, the ONLY URL builder.
data class LinkRule(val label: String, val handle: Regex, val hosts: List<String>, val path: Regex?, val atPrefix: Boolean, val placeholder: String, val hint: String)
val LINK_PLATFORMS = listOf("x", "instagram", "tiktok", "youtube", "twitch", "github", "reddit", "spotify", "discord", "bluesky", "medal")
const val LINKS_MAX = 6
val LINK_RULES: Map<String, LinkRule> = mapOf(
    "x" to LinkRule("X", Regex("^[A-Za-z0-9_]{1,15}$"), listOf("x.com", "twitter.com", "mobile.twitter.com"), Regex("^/([^/]+)/?$"), true, "@handle", "1-15 letters, digits or _"),
    "instagram" to LinkRule("Instagram", Regex("^(?!\\.)(?!.*\\.\\.)[A-Za-z0-9._]{1,30}(?<!\\.)$"), listOf("instagram.com"), Regex("^/([^/]+)/?$"), true, "@handle", "1-30 letters, digits, . or _"),
    "tiktok" to LinkRule("TikTok", Regex("^[A-Za-z0-9._]{2,24}$"), listOf("tiktok.com"), Regex("^/@([^/]+)/?$"), true, "@handle", "2-24 letters, digits, . or _"),
    "youtube" to LinkRule("YouTube", Regex("^[A-Za-z0-9._-]{3,30}$"), listOf("youtube.com", "m.youtube.com"), Regex("^/@([^/]+)/?$"), true, "@handle", "your @handle: 3-30 letters, digits, . _ or -"),
    "twitch" to LinkRule("Twitch", Regex("^[A-Za-z0-9_]{4,25}$"), listOf("twitch.tv"), Regex("^/([^/]+)/?$"), true, "username", "4-25 letters, digits or _"),
    "github" to LinkRule("GitHub", Regex("^(?!.*--)[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$"), listOf("github.com"), Regex("^/([^/]+)/?$"), false, "username", "1-39 letters, digits or single hyphens"),
    "reddit" to LinkRule("Reddit", Regex("^[A-Za-z0-9_-]{3,20}$"), listOf("reddit.com", "old.reddit.com"), Regex("^/(?:u|user)/([^/]+)/?$"), false, "username (without u/)", "3-20 letters, digits, _ or -"),
    "spotify" to LinkRule("Spotify", Regex("^[A-Za-z0-9_.-]{1,40}$"), listOf("open.spotify.com"), Regex("^/user/([^/]+)/?$"), false, "user id or profile link", "your Spotify user id"),
    "discord" to LinkRule("Discord", Regex("^[a-z0-9_.]{2,32}$"), emptyList(), null, false, "username", "your lowercase username (shown as text, never a link)"),
    "bluesky" to LinkRule("Bluesky", Regex("^(?=.{4,253}$)(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\\.)+[a-z](?:[a-z0-9-]{0,61}[a-z0-9])?$"), listOf("bsky.app"), Regex("^/profile/([^/]+)/?$"), false, "name.bsky.social", "your lowercase handle"),
    "medal" to LinkRule("Medal", Regex("^[A-Za-z0-9_.-]{2,32}$"), listOf("medal.tv"), Regex("^/(?:u|users)/([^/]+)/?$"), true, "username or medal.tv link", "2-32 letters, digits, . _ or -"),
)
fun parseLinkInput(platform: String, raw: String): String? {
    val rule = LINK_RULES[platform] ?: return null
    var s = raw.trim()
    if (s.isEmpty() || s.length > 200) return null
    if (Regex("^[a-z][a-z0-9+.-]*:", RegexOption.IGNORE_CASE).containsMatchIn(s) || s.startsWith("//")) {
        val pathRe = rule.path ?: return null
        val u = runCatching { java.net.URI(if (s.startsWith("//")) "https:$s" else s) }.getOrNull() ?: return null
        if (u.scheme !in listOf("http", "https") || u.userInfo != null || u.port != -1) return null
        val host = (u.host ?: return null).lowercase().removePrefix("www.")
        if (host !in rule.hosts) return null
        s = runCatching { java.net.URLDecoder.decode(pathRe.matchEntire(u.rawPath ?: "")?.groupValues?.get(1) ?: return null, "UTF-8") }.getOrNull() ?: return null
    } else if (rule.atPrefix && s.startsWith("@")) s = s.drop(1)
    return if (rule.handle.matches(s)) s else null
}
fun displayHandle(platform: String, handle: String) = if (LINK_RULES[platform]?.atPrefix == true) "@$handle" else handle
fun profileLinkUrl(platform: String, handle: String): String? {
    val rule = LINK_RULES[platform] ?: return null
    if (!rule.handle.matches(handle)) return null
    val h = java.net.URLEncoder.encode(handle, "UTF-8").replace("+", "%20")
    return when (platform) {
        "x" -> "https://x.com/$h"; "instagram" -> "https://www.instagram.com/$h/"; "tiktok" -> "https://www.tiktok.com/@$h"
        "youtube" -> "https://www.youtube.com/@$h"; "twitch" -> "https://www.twitch.tv/$h"; "github" -> "https://github.com/$h"
        "reddit" -> "https://www.reddit.com/user/$h"; "spotify" -> "https://open.spotify.com/user/$h"; "bluesky" -> "https://bsky.app/profile/$h"
        "medal" -> "https://medal.tv/u/$h"; else -> null
    }
}
fun steamProfileUrl(id: String) = if (Regex("^7656119\\d{10}$").matches(id)) "https://steamcommunity.com/profiles/$id" else "https://steamcommunity.com/"
