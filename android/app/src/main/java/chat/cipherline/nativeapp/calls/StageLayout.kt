package chat.cipherline.nativeapp.calls

/**
 * The in-call layout decision (docs/design/call-layouts.md), as plain Kotlin so every row of the
 * state table is a unit test (StageLayoutTest) and the UI only draws what this decides.
 *
 *  - Nobody on camera, no screen share  -> [Mode.Roster]: the call screen IS the people list.
 *  - Any video (a camera or a share)   -> [Mode.Grid] (adaptive grid of the video, everyone else in
 *    one audio row) or [Mode.Focus] (one thing big + a filmstrip of the other videos).
 *  - Watching a share focuses it (Auto); the visible Grid / Focus switch overrides that.
 *  - A share you have NOT chosen to watch is still a video item (a "Watch" card), never only an
 *    avatar: in a big call it used to fall into the audio strip with no way to watch it.
 *  - A person who shares AND has a camera is two items (share + camera): the camera used to vanish.
 *
 * It also decides what each item should RECEIVE ([Plan.quality]): the low simulcast layer for
 * thumbnails and dense grids, high only for the one focused thing, nothing for what is off screen.
 */
object StageLayout {
    enum class Mode { Roster, Grid, Focus }
    enum class Kind { Camera, Share, ShareGate }
    enum class Quality { Off, Low, Medium, High }
    /** What the person chose with the header switch. Auto = Grid, or Focus while you watch a share. */
    enum class UserMode { Auto, Grid, Focus }

    /** One person as the layout sees them. */
    data class Person(
        val id: String,
        val isLocal: Boolean,
        /** A camera that is on (and not hidden by this viewer). */
        val camera: Boolean,
        /** A share this viewer watches (receives). */
        val shareWatched: Boolean = false,
        /** A share this viewer has NOT chosen to watch yet (desktop ScreenShareGate). */
        val shareUnwatched: Boolean = false,
    )

    data class Item(val id: String, val kind: Kind) {
        val key get() = key(id, kind)
        val isVideo get() = kind != Kind.ShareGate
    }

    fun key(id: String, kind: Kind) = "$id|${kind.name}"

    data class Plan(
        val mode: Mode,
        /** Grid: every item in page order. Focus: the main item first, then the strip. */
        val items: List<Item>,
        /** People with no item on the stage (audio row / strip avatars). Your own id included when you have no camera tile. */
        val audio: List<String>,
        val pageSize: Int,
        val main: Item? = null,
    ) {
        val pages get() = if (mode == Mode.Grid) ((items.size + pageSize - 1) / pageSize).coerceAtLeast(1) else 1
        fun page(i: Int): List<Item> = items.drop(i * pageSize).take(pageSize)
        val strip get() = if (mode == Mode.Focus) items.filter { it != main } else emptyList()
    }

    /** Grid page: 6 in both orientations (2×3 portrait, 3×2 landscape) — readable on a 360 dp phone. */
    const val PAGE = 6

    /**
     * [order] = the stable item order from [StableOrder] (keys); items missing from it are appended
     * in the natural order (shares, then cameras in [people] order, your own camera last).
     * [focusKey] = an item the person tapped / pinned (wins in any mode). [speaker] = the active
     * speaker after hysteresis (Focus with nothing chosen follows them).
     */
    fun plan(
        people: List<Person>,
        userMode: UserMode = UserMode.Auto,
        focusKey: String? = null,
        speaker: String? = null,
        order: List<String> = emptyList(),
        lastWatched: String? = null,
    ): Plan {
        val remotes = people.filter { !it.isLocal }
        val me = people.firstOrNull { it.isLocal }
        // android-call-2 (owner 2026-11-20): no floating self-preview anywhere. Your camera is a tile in the grid like everyone
        // else's (1:1 included); camera off = you are an entry like any other person with their camera off.
        val natural = buildList {
            for (p in remotes) if (p.shareWatched) add(Item(p.id, Kind.Share)) else if (p.shareUnwatched) add(Item(p.id, Kind.ShareGate))
            for (p in remotes) if (p.camera) add(Item(p.id, Kind.Camera))
            if (me != null && me.camera) add(Item(me.id, Kind.Camera))
        }
        val byKey = natural.associateBy { it.key }
        val items = order.mapNotNull { byKey[it] } + natural.filter { it.key !in order }
        val onStage = items.map { it.id }.toSet()
        val audio = (listOfNotNull(me?.takeIf { it.id !in onStage }) + remotes.filter { it.id !in onStage }).map { it.id }
        if (items.isEmpty()) return Plan(Mode.Roster, emptyList(), audio, PAGE)
        val watched = items.filter { it.kind == Kind.Share }
        val chosen = focusKey?.let { byKey[it] }
        val focus = when {
            chosen != null -> true
            userMode == UserMode.Grid -> false
            userMode == UserMode.Focus -> true
            else -> watched.isNotEmpty()
        }
        // Focus needs something else to look at; one item alone is a 1-up grid (same picture, no empty strip).
        if (!focus || items.size + audio.size <= 1) return Plan(Mode.Grid, items, audio, PAGE)
        // Shares lead, always (owner L3): a speaker never displaces one; an unwatched share's Watch card is the big item too.
        val main = chosen
            ?: watched.firstOrNull { it.id == lastWatched } ?: watched.firstOrNull()
            ?: items.firstOrNull { it.kind == Kind.ShareGate }
            ?: items.firstOrNull { it.kind == Kind.Camera && it.id == speaker }
            ?: items.firstOrNull { it.kind == Kind.Camera && !(people.firstOrNull { p -> p.id == it.id }?.isLocal ?: false) }
            ?: items.first()
        // android-call-2 (owner 2026-11-20): your own camera is the FIRST tile under (portrait) / beside (landscape) the focused
        // item; then the presenter's own camera next to their share; then everything else in stable order.
        val rest = items.filter { it != main }.sortedBy {
            when {
                it.kind == Kind.Camera && it.id == me?.id -> 0
                main.kind == Kind.Share && it.id == main.id -> 1
                else -> 2
            }
        }
        return Plan(Mode.Focus, listOf(main) + rest, audio, PAGE, main)
    }

    /**
     * Settings > Incoming video quality on top of the layout's ask (desktop copy): "reduced" = every camera low except the
     * focused one; "datasaver" = everything low, the focused one medium. "auto" = the layout's ask.
     */
    fun incomingMode(q: Quality, mode: String): Quality = when (mode) {
        "reduced" -> if (q == Quality.Medium) Quality.Low else q
        "datasaver" -> when (q) { Quality.High -> Quality.Medium; Quality.Medium -> Quality.Low; else -> q }
        else -> q
    }

    /** Grid shape for [n] items on one page: columns × rows. */
    fun gridShape(n: Int, landscape: Boolean): Pair<Int, Int> = when {
        n <= 1 -> 1 to 1
        n == 2 -> if (landscape) 2 to 1 else 1 to 2
        n == 3 -> if (landscape) 3 to 1 else 2 to 2
        n == 4 -> 2 to 2
        else -> if (landscape) 3 to 2 else 2 to 3
    }

    /**
     * What each video item should receive. Grid: the page you see only — 1 up gets the high layer,
     * 2 up medium, 3+ up the low layer; other pages nothing. Focus: the main item high, the strip
     * items in view low ([stripVisible]; null = all of them), the rest nothing. [fullscreen] = the
     * one item in the fullscreen viewer (high) with its swipe neighbours ([neighbours], low).
     * [background] = the app is not visible: nothing, except the PiP item ([pip], low; a share medium).
     */
    /**
     * calls-ux-2 (B2): the PiP grace — everything the stage was receiving, capped at the low layer, plus the PiP item at what PiP
     * asks for (a share keeps its full layer, as in [quality]'s background case).
     */
    fun pipGrace(stage: Map<String, Quality>, pip: String?): Map<String, Quality> {
        val out = HashMap<String, Quality>()
        for ((k, q) in stage) if (q != Quality.Off) out[k] = if (k.endsWith("|" + Kind.Share.name)) Quality.High else Quality.Low
        pip?.let { out[it] = if (it.endsWith("|" + Kind.Share.name)) Quality.High else maxOf(out[it] ?: Quality.Low, Quality.Low) }
        return out
    }

    fun quality(
        plan: Plan,
        page: Int = 0,
        stripVisible: Set<String>? = null,
        fullscreen: String? = null,
        neighbours: Set<String> = emptySet(),
        background: Boolean = false,
        pip: String? = null,
        cap: Quality = Quality.High,
    ): Map<String, Quality> {
        val out = HashMap<String, Quality>()
        fun put(k: String, q0: Quality, shareFull: Boolean = false, shareLow: Boolean = false) {
            // A visible SHARE does not ask for a camera-style layer (share-rx lane, desktop pickShareLayer). The fullscreen viewer and
            // PiP keep the FULL layer ([shareFull]: reading text there needs every pixel / the window is not measured). On the stage
            // (calls-4) it asks Medium = "the layer that fits the picture as shown": CallRoom picks the sharer's lighter copy
            // (<= 720p, <= 30 fps) unless the view needs more pixels than that covers (ShareLayerPick, desktop's rule), because a
            // phone cannot show a 3440x1440 / 77 fps / 24 Mbit/s layer and dropped a third of its frames. The lighter copy can be
            // switched off by the sharer (0 kbit/s, a frozen picture): CallRoom lifts a share whose lighter copy delivers nothing
            // to the full layer (desktop ShareLossFallback), and the decoder-backlog fallback (setShareLow) still caps it low.
            val q = if (q0 != Quality.Off && k.endsWith("|" + Kind.Share.name)) (if (shareFull) Quality.High else if (shareLow) Quality.Low else Quality.Medium) else q0
            val c = if (q.ordinal > cap.ordinal) cap else q; if ((out[k]?.ordinal ?: -1) < c.ordinal) out[k] = c
        }
        if (background) {
            pip?.let { put(it, Quality.Low, shareFull = true) } // a share is lifted to its full layer by put()
            return out
        }
        if (fullscreen != null) {
            put(fullscreen, Quality.High, shareFull = true)
            for (n in neighbours) put(n, Quality.Low, shareLow = true) // off screen: a neighbour share takes the lighter copy too
            return out
        }
        when (plan.mode) {
            Mode.Roster -> {}
            Mode.Grid -> {
                val shown = plan.page(page.coerceIn(0, plan.pages - 1)).filter { it.isVideo }
                val q = when (plan.page(page.coerceIn(0, plan.pages - 1)).size) { 1 -> Quality.High; 2 -> Quality.Medium; else -> Quality.Low }
                for (i in shown) put(i.key, q)
            }
            Mode.Focus -> {
                plan.main?.takeIf { it.isVideo }?.let { put(it.key, Quality.High) }
                for (i in plan.strip) if (i.isVideo && (stripVisible == null || i.key in stripVisible)) put(i.key, Quality.Low)
            }
        }
        return out
    }
}

/**
 * Keeps the grid order stable while people talk (owner: no layouts jumping). New items are appended,
 * gone items dropped. An active speaker who is OFF page 1 is promoted only after talking for
 * [holdMs] and at most once per [cooldownMs], swapping places with the page-1 camera that spoke
 * longest ago — one swap, never a reshuffle. Shares stay at the front; your own camera keeps the
 * last slot of page 1.
 */
class StableOrder(private val holdMs: Long = 1_500, private val cooldownMs: Long = 5_000) {
    private var order = mutableListOf<String>()
    private var lastSwap = Long.MIN_VALUE / 2
    private var talkingSince = HashMap<String, Long>()

    fun current(): List<String> = order.toList()

    /**
     * [items] = natural item keys this frame (from [StageLayout.plan] with an empty order);
     * [speaking] = person ids speaking now; [spoke] = person id -> last-spoke time (ms);
     * [selfKey] = your own camera item, kept at the end of page 1.
     */
    fun update(items: List<StageLayout.Item>, speaking: Set<String>, spoke: Map<String, Long>, now: Long, pageSize: Int = StageLayout.PAGE, selfKey: String? = null): List<String> {
        val keys = items.map { it.key }
        order.retainAll(keys.toSet())
        // Shares first (in arrival order), then everything else in arrival order.
        for (k in keys) if (k !in order) {
            if (k.endsWith("|" + StageLayout.Kind.Camera.name)) order.add(k) else order.add(order.indexOfFirst { it.endsWith("|" + StageLayout.Kind.Camera.name) }.let { if (it < 0) order.size else it }, k)
        }
        // Your own camera: last slot of page 1 (or last overall when everything fits on one page).
        if (selfKey != null && selfKey in order) {
            order.remove(selfKey)
            order.add(minOf(pageSize - 1, order.size), selfKey)
        }
        for (id in talkingSince.keys.toList()) if (id !in speaking) talkingSince.remove(id)
        for (id in speaking) talkingSince.putIfAbsent(id, now)
        if (order.size > pageSize && now - lastSwap >= cooldownMs) {
            val page1 = order.take(pageSize)
            val candidate = speaking.filter { now - (talkingSince[it] ?: now) >= holdMs }
                .map { StageLayout.key(it, StageLayout.Kind.Camera) }
                .firstOrNull { it in order && it !in page1 }
            if (candidate != null) {
                val victim = page1.filter { it.endsWith("|" + StageLayout.Kind.Camera.name) && it != selfKey && it.substringBefore('|') !in speaking }
                    .minByOrNull { spoke[it.substringBefore('|')] ?: 0L }
                if (victim != null) {
                    val a = order.indexOf(victim); val b = order.indexOf(candidate)
                    order[a] = candidate; order[b] = victim
                    lastSwap = now
                }
            }
        }
        return order.toList()
    }
}

/**
 * The active speaker for Focus ("speaker view") with hysteresis: a new speaker takes the stage only
 * after talking for [holdMs], and the stage changes at most once per [minShowMs]. Silence keeps the
 * last speaker up (no flicker back to someone else).
 */
class SpeakerPick(private val holdMs: Long = 1_200, private val minShowMs: Long = 3_000) {
    var current: String? = null; private set
    private var since = Long.MIN_VALUE / 2
    private val talking = HashMap<String, Long>()

    fun update(speaking: Set<String>, candidates: Set<String>, now: Long): String? {
        for (id in talking.keys.toList()) if (id !in speaking) talking.remove(id)
        for (id in speaking) talking.putIfAbsent(id, now)
        if (current != null && current !in candidates) { current = null }
        val ready = speaking.filter { it in candidates && now - (talking[it] ?: now) >= holdMs }
        if (current == null) {
            current = ready.minByOrNull { talking[it] ?: now } ?: candidates.firstOrNull()
            since = now
        } else if (current !in speaking && ready.isNotEmpty() && now - since >= minShowMs) {
            current = ready.minByOrNull { talking[it] ?: now }; since = now
        }
        return current
    }
}
