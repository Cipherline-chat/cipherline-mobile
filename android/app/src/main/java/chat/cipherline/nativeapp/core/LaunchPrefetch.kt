package chat.cipherline.nativeapp.core

import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.FriendsFfi
import uniffi.cl_ffi.ServerFfi

/**
 * speed round (Android lane): what Home's FIRST frame needs, read once on a worker the moment the engine is open, so the first composition
 * of Home / Servers fills its state from memory instead of calling the core from `remember {}` initializers on the main thread.
 *
 * The desktop's pattern (boot list cache -> `markSettled('cache')`): the last local state paints at once and the normal refresh runs behind it.
 * Nothing here is new data and nothing goes to disk: it is the same local-database read the screens made themselves, made earlier, off main.
 * Read by Home ([takeHome]) and, as a peek, by the Servers page and the checklist card; a seed older than [MAX_AGE_MS] or for another account is not used. A miss (the
 * worker has not finished) simply reads on a worker in the screen, as before.
 */
object LaunchPrefetch {
    class Home(
        val me: String,
        val conversations: List<ConversationFfi>,
        val friends: FriendsFfi?,
        val drafts: Map<String, String>,
        val servers: List<ServerFfi>?,
        val rail: List<uniffi.cl_ffi.RailItemFfi>,
        val lastServer: String?,
        /** The "Finish setting up" card's visibility (desktop OnboardingChecklist): one setting read, so the card is in the first frame instead of a core call in its `remember {}`. */
        val checklist: Boolean,
        /** When it was read: a seed older than [MAX_AGE_MS] is not used (a screen composed much later reads fresh). */
        val at: Long,
    )

    private const val MAX_AGE_MS = 20_000L
    @Volatile private var home: Home? = null
    @Volatile private var started = false
    /** Auto-decrypt limit (one setting read, same for every attachment row; it used to be a core call in each row's `remember`). */
    @Volatile private var autoLimit: Long = -1L

    /** Start the worker. Idempotent; call right after the engine is open and before `setContent`. */
    fun start() {
        if (started || !Core.isOpen) return
        started = true
        Thread {
            runCatching {
                val t0 = android.os.SystemClock.elapsedRealtime()
                val e = Core.engine
                if (!e.isSignedIn() && !Core.demo) return@runCatching
                val me = Core.me ?: return@runCatching
                val convs = e.conversations()
                val friends = e.friends()
                val drafts = runCatching { e.draftPreviews().associate { it.conversationId to it.text } }.getOrDefault(emptyMap())
                val servers = runCatching { e.servers() }.getOrNull()
                val rail = runCatching { e.railLayout() }.getOrDefault(emptyList())
                val last = runCatching { e.setting("servers.last_selected") }.getOrNull()
                autoLimit = runCatching { e.autoDecryptLimit() }.getOrDefault(-1L)
                val checklist = runCatching { e.checklistVisible() }.getOrDefault(false)
                // The avatars of the first screenful, decoded from their stored thumbnails BEFORE Home is published, so its first frame has the pictures.
                runCatching { Avatars.seed(convs.take(14).mapNotNull { it.otherUserId }) }
                home = Home(me, convs, friends, drafts, servers, rail, last, checklist, android.os.SystemClock.elapsedRealtime())
                PerfMarks.launch("prefetch.home ready (${convs.size} chats, ${android.os.SystemClock.elapsedRealtime() - t0} ms on the worker)")
                // After Home is out: the rest of the avatars, and the selected server's pane (one batched `server_open`), so the Servers page draws at once too.
                runCatching { Avatars.seed(convs.drop(14).take(40).mapNotNull { it.otherUserId }) }
                runCatching {
                    val sel = servers?.firstOrNull { it.serverId == last } ?: servers?.firstOrNull()
                    if (sel != null) {
                        val c = chat.cipherline.nativeapp.ui.loadCollapsed(sel.serverId)
                        chat.cipherline.nativeapp.ui.ServerPaneCache.remember(sel.serverId, e.serverOpen(sel.serverId, c.toList()), c)
                    }
                }
                PerfMarks.launch("prefetch.rest ready (${android.os.SystemClock.elapsedRealtime() - t0} ms on the worker)")
            }
        }.apply { name = "cl-launch-prefetch"; priority = Thread.NORM_PRIORITY - 1; isDaemon = true }.start()
    }

    /** The prefetched Home state for the account that is signed in now (null on a miss, another account, or a seed older than [MAX_AGE_MS]). */
    @Synchronized fun takeHome(): Home? {
        val h = home ?: return null
        val me = Core.me
        if (me == null || h.me != me || android.os.SystemClock.elapsedRealtime() - h.at > MAX_AGE_MS) { home = null; return null }
        return h
    }

    /** Read-only peek for the second consumer of the same read (ServersScreen shares what HomeScreen took). */
    fun peekHome(): Home? { val h = home ?: return null; return if (Core.me == h.me && android.os.SystemClock.elapsedRealtime() - h.at <= MAX_AGE_MS) h else null }

    /** Drop everything (sign-out / account switch). */
    @Synchronized fun clear() { home = null; autoLimit = -1L; started = false }

    /** The auto-decrypt limit: the prefetched value, else one read (cached from then on). */
    fun autoDecryptLimit(): Long {
        val v = autoLimit
        if (v >= 0) return v
        return runCatching { Core.engine.autoDecryptLimit() }.getOrDefault(0L).also { autoLimit = it }
    }
}
