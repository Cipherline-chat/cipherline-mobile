package chat.cipherline.nativeapp.ui

import kotlinx.coroutines.Job
import kotlinx.coroutines.withTimeoutOrNull

// channel-blank (owner 2026-11-25: "server channels are just blank, they don't say waiting for channel keys"): the pieces of a
// thread's first load that decide what the reader sees before any row exists. Pure, so they are unit-tested (ThreadLoadTest).

/** What fills a thread's feed area while it has no rows. */
enum class FeedFill { None, Spinner, Empty }

/**
 * [empty]: no rows; [isChannel]: a server channel; [loading]: its first key pull + history fetch is running; [held]: the key-wait
 * pane holds the list (its layer owns the screen). Desktop ChatPane: no rows + fetching = a spinner, no rows + settled = the empty
 * copy. The phones showed NOTHING while a channel was loading (the empty copy was held back and nothing replaced it).
 */
/** DEV-stack builds only (`setprop log.tag.CLSLOWREAD DEBUG`): a worker read of a gate takes 5 s longer, so the unread-yet state can be looked at. */
internal fun devSlowRead() { if (chat.cipherline.nativeapp.BuildConfig.IS_DEV && chat.cipherline.nativeapp.core.ClLog.isLoggable("CLSLOWREAD", chat.cipherline.nativeapp.core.ClLog.DEBUG)) Thread.sleep(5000) }

/** What the composer slot shows. `Held` = the gates have not been read yet (a seed miss): the NORMAL composer's layout, but not usable. */
enum class ComposerSlot { Held, ReadOnly, KeyWait, Normal }

/** Fail closed: nothing that could post is offered until the gates AND the frozen state are known (a seeded open knows both at once). */
fun composerSlot(gatesKnown: Boolean, frozenKnown: Boolean, canSend: Boolean, keyWaiting: Boolean): ComposerSlot = when {
    !gatesKnown || !frozenKnown -> ComposerSlot.Held
    !canSend -> ComposerSlot.ReadOnly
    keyWaiting -> ComposerSlot.KeyWait
    else -> ComposerSlot.Normal
}

/** May anything be sent / reacted from this thread right now? */
fun mayPost(gatesKnown: Boolean, frozenKnown: Boolean, canSend: Boolean, frozen: Boolean): Boolean = gatesKnown && frozenKnown && canSend && !frozen

fun feedFill(empty: Boolean, isChannel: Boolean, loading: Boolean, held: Boolean): FeedFill = when {
    !empty -> FeedFill.None
    !isChannel -> FeedFill.Empty
    held -> FeedFill.None
    loading -> FeedFill.Spinner
    else -> FeedFill.Empty
}

/**
 * ios-swipe-hitch (owner 2026-11-25, iPhone; same shape here): channels whose first fetch completed in this process. Re-opening one that is empty
 * shows the empty copy at once, so it moves with the page's push, instead of a spinner that turns into the copy after the network round trip.
 */
object ChannelSyncMemo {
    private val ids = java.util.concurrent.ConcurrentHashMap.newKeySet<String>()
    fun has(id: String) = ids.contains(id)
    fun remember(id: String) { ids.add(id) }
}

/** Waits for [job] at most [ms] milliseconds. The job itself keeps running: only the wait ends (a channel open stops waiting
 *  for a slow key pull and fetches history; the pull goes on and the page heals when its keys land). */
suspend fun awaitAtMost(ms: Long, job: Job) { withTimeoutOrNull(ms) { job.join() } }
