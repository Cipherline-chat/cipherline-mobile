package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.core.Core
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.pointerInput
import java.util.concurrent.ConcurrentHashMap

/**
 * nav-android: the emoji picker's category list (Frequently Used, Server emojis, My Emojis and the ~1 900 standard emojis) read
 * OFF the UI thread before the picker opens. `emojiCategoriesFor` used to run in the picker's first composition, on the UI thread,
 * in the frame the sheet starts to slide (6-23 ms of FFI + decode on the farm emulator).
 *
 * [press] starts the read on a worker at TOUCH-DOWN on the composer's emoji button (the finger's dwell, ~60-150 ms, is the head start; the
 * keyboard sliding down first adds more), so nothing is read or allocated for chats where the picker is never opened. If the click lands
 * before the read finished, the picker JOINS that read ([peek] waits for it) instead of starting a second one: never slower than before.
 * A recorded use (a pick, an autocomplete pick: the only places Frequently Used changes)
 * drops every warmed list at once ([used]) and re-reads this one 800 ms later on a worker, so the picker never shows an old
 * Frequently Used. The picker takes the warmed list for its first frame ([peek]); its own worker read right after replaces it if
 * it differs (a server's emoji list arrived meanwhile). A miss reads synchronously, exactly as before.
 * Keyed by server (null = DMs / groups), skin tone and [PersonalEmojis.version], so a skin or My Emojis change never shows stale.
 */
object EmojiPickerWarm {
    private data class Key(val serverId: String?, val skin: Int, val version: Int)
    private val memo = ConcurrentHashMap<Key, List<uniffi.cl_ffi.EmojiCategoryFfi>>()

    private fun key(serverId: String?, skin: Int, version: Int) = Key(serverId, skin, version)

    /** Worker thread only. */
    fun warm(serverId: String?) {
        runCatching {
            val skin = Core.engine.emojiSkin().toInt()
            val v = PersonalEmojis.version.intValue
            val list = Core.engine.emojiCategoriesFor(serverId)
            if (memo.size > 8) memo.clear()
            memo[key(serverId, skin, v)] = list
        }
    }

    private val worker = java.util.concurrent.Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "emoji-warm").apply { isDaemon = true } }

    /** Frequently Used changed: forget every warmed list now, re-read [serverId]'s off the UI thread shortly after. */
    fun used(serverId: String?) {
        memo.clear()
        worker.schedule({ warm(serverId) }, 800, java.util.concurrent.TimeUnit.MILLISECONDS)
    }

    @Volatile private var inFlight: Pair<String?, java.util.concurrent.Future<*>>? = null

    /** Touch-down on the emoji button: read [serverId]'s list on the worker (a no-op when it is already warm or being read). */
    fun press(serverId: String?) {
        val f = inFlight
        if (f != null && f.first == serverId && !f.second.isDone) return
        inFlight = serverId to worker.submit { warm(serverId) }
    }

    /** The warmed list, joining a read [press] started for the same server (the UI thread waits only for what is left of it). */
    fun peek(serverId: String?, skin: Int, version: Int): List<uniffi.cl_ffi.EmojiCategoryFfi>? {
        memo[key(serverId, skin, version)]?.let { return it }
        val f = inFlight
        if (f != null && f.first == serverId && !f.second.isDone) runCatching { f.second.get(2, java.util.concurrent.TimeUnit.SECONDS) }
        return memo[key(serverId, skin, version)]
    }

    fun put(serverId: String?, skin: Int, version: Int, list: List<uniffi.cl_ffi.EmojiCategoryFfi>) { memo[key(serverId, skin, version)] = list }
}

/** Calls [onPress] at touch-down (INITIAL pass, consumes nothing: the click, ripple and accessibility behave exactly as before). */
fun androidx.compose.ui.Modifier.pressStarts(onPress: () -> Unit): androidx.compose.ui.Modifier =
    this.pointerInput(Unit) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, pass = androidx.compose.ui.input.pointer.PointerEventPass.Initial)
            onPress()
        }
    }
