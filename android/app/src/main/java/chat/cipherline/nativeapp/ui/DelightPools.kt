package chat.cipherline.nativeapp.ui

/**
 * Desktop's copy pools for the small personality touches (`utils/eggPools.ts`, `utils/composerFun.ts`),
 * ported verbatim. Structural triggers only (counts, clock, typed channel NAME): nothing here ever
 * sees message text. CHAT-077 / 106 / 124 / 151, SOC-104.
 */
object DelightPools {
    fun <T> pickRotating(pool: List<T>, seq: Int): T = pool[((seq % pool.size) + pool.size) % pool.size]
    fun <T> pickEscalating(pool: List<T>, step: Int): T = if (step < 0) pool[0] else pool[minOf(step, pool.size - 1)]

    // ── attachment uploads (CHAT-077) ──
    val ENCRYPTING_POOL = listOf("Encrypting…", "Scrambling bits…", "Doing the math…", "Locking it up…")
    val UPLOAD_STREAK_POOL = listOf("Encrypting. Again.", "Encrypting. Still.", "Yes, this one too.", "Same math, new file.")
    const val UPLOAD_STREAK_AT = 3

    /** Desktop `uploadLabel`: per-filename (stable, never rerolls mid-upload) until the third in a row, then the streak pool. */
    fun uploadLabel(filename: String, streak: Int): String {
        if (streak >= UPLOAD_STREAK_AT) return pickEscalating(UPLOAD_STREAK_POOL, streak - UPLOAD_STREAK_AT)
        val hash = filename.length * 31 + (filename.firstOrNull()?.code ?: 0)
        return ENCRYPTING_POOL[hash % ENCRYPTING_POOL.size]
    }

    private var streak = 0
    /** Called once per upload when it is first drawn (desktop `beginUploadLabel`). */
    fun nextUploadLabel(filename: String): String { val l = uploadLabel(filename, streak); streak++; return l }
    /** "In a row" means in this conversation: switching chats starts over. */
    fun resetUploadStreak() { streak = 0 }

    // ── header lock poke (CHAT-124) ──
    val LOCK_POOL = listOf("still encrypted.", "yes, still.", "it’s not going to stop being encrypted.", "…")

    // ── channel naming (CHAT-151) ──
    val CHANNEL_NAME_EGGS: Map<String, List<String>> = mapOf(
        "general" to listOf("the default. bold.", "every server has one. this one’s encrypted, at least.", "naming is hard. we get it."),
        "memes" to listOf("encrypted memes. same as unencrypted memes, but private.", "the server can’t see them either. tragic.", "hope they’re good ones."),
        "random" to listOf("a channel for everything, which means a channel for nothing.", "where topics go to stop being topics.", "no theme, no rules, still encrypted."),
        "announcements" to listOf("it’ll get two posts, then silence. every time.", "the one channel nobody mutes. allegedly.", "big words go here, apparently."),
    )
    val CHANNEL_NAME_IMPATIENCE = listOf("still-nothing", "type-anything", "we-can-wait", "any-word-will-do", "literally-any-word", "the-cursor-is-right-there")
    const val IMPATIENCE_AFTER_FOCUSES = 4

    /** Desktop `channelNameEgg`: trims, lowercases, drops a leading `#`, spaces -> `-`; null for anything else. */
    fun channelNameEgg(raw: String, seq: Int): String? {
        val key = raw.trim().lowercase().replace(Regex("^#+"), "").replace(Regex("\\s+"), "-")
        return CHANNEL_NAME_EGGS[key]?.let { pickRotating(it, seq) }
    }

    // ── composer send touches (CHAT-106) ──
    val ON_THE_HOUR_LINES = listOf("Right on the hour.", "Sent at exactly :00.", "Top of the hour. Nice timing.")
    val FIRST_TODAY_MORNING_LINES = listOf("Good morning.", "Morning. First one’s out.", "And the day begins.")
    val FIRST_TODAY_LINES = listOf("First message today.", "That’s today’s first.", "Day’s first message, out.")
    val RARE_SEND_LINES = listOf("Off it goes.", "And just like that.", "Another one.", "Sent. Carry on.", "One more for the pile.", "Gone. Edit still works.")
    val ARROW_UP_NOTHING_LINES = listOf("nothing of yours to edit yet", "↑ edits your last message, once there is one", "no recent message of yours here")
    const val FIRST_TODAY_CHANCE = 1.0 / 8
    const val RARE_SEND_LINE_CHANCE = 1.0 / 400

    fun firstTodayPool(hour: Int) = if (hour in 5..11) FIRST_TODAY_MORNING_LINES else FIRST_TODAY_LINES

    /** Desktop `useEasterEggs` send touch: on the hour (:00) always, else the day's first send 1 in 8, else any send 1 in 400. Null = no line. */
    fun sendLine(minute: Int, hour: Int, firstOfDay: Boolean, rand: () -> Double = Math::random): String? {
        fun pick(pool: List<String>) = pool[minOf(pool.size - 1, (rand() * pool.size).toInt())]
        if (minute == 0) return pick(ON_THE_HOUR_LINES)
        if (firstOfDay && rand() < FIRST_TODAY_CHANCE) return pick(firstTodayPool(hour))
        if (rand() < RARE_SEND_LINE_CHANCE) return pick(RARE_SEND_LINES)
        return null
    }
}
