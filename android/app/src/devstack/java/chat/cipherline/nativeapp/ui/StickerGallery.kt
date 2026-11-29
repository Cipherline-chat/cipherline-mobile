package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.MessageFfi
import java.time.LocalDate
import java.time.ZoneId

/**
 * DEV builds only (src/devstack, compiled out of Release): the sticker screens on a signed-in dev account. The dev API has no sticker routes
 * (docs/handoff/stickers.md), so SERVER stickers cannot resolve here; personal stickers are real (added to My stickers through the real core
 * with generated pictures). `adb shell am start -n chat.cipherline.app/chat.cipherline.nativeapp.MainActivity --es page stickers --es screen rows`
 * screens: rows | picker | viewer | card | server        extras: --es theme light|dark
 */
private const val WAVE = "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"
private const val PARTY = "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"
private const val WIDE = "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"

private fun bytes(b64: String) = android.util.Base64.decode(b64, android.util.Base64.DEFAULT)

private fun row(id: String, sticker: String?, name: String, mine: Boolean, replyTo: String? = null, status: String = "received", text: String? = null) = MessageFfi(
    cardStyle = null, card = null, saved = false, saveGlyph = false, pinned = false, seen = false, inviteCode = null, safety = null, embeds = emptyList(), hideText = false,
    klipy = null, expiresAtMs = null, attachment = null, call = null, systemText = null, systemTint = "none", authorName = if (mine) "You" else "Robin", replyToAuthor = if (replyTo != null) "Robin" else null,
    replyToSnippet = replyTo, replyToTargetId = null, replyToState = if (replyTo != null) "ok" else "", isMine = mine, edited = false, id = id, conversationId = "c", authorKey = if (mine) "me" else "robin", shownAt = "2026-11-22T10:00:00.000Z",
    imported = null, authorUserId = if (mine) "me" else "u2", kind = "text",
    contentJson = if (sticker != null) "{\"type\":\"text\",\"text\":\"[Sticker: $name]\",\"sticker\":$sticker}" else "{\"type\":\"text\"}",
    bodyText = text ?: "[Sticker: $name]", bodyRaw = text ?: "[Sticker: $name]", sentAt = "2026-11-22T10:0${id.takeLast(1)}:00.000Z", orderAt = "2026-11-22T10:0${id.takeLast(1)}:00.000Z", status = status, placeholder = false, replyToId = if (replyTo != null) "x" else null, reactions = emptyList())

@Composable
fun StickerGallery(screen: String, theme: String? = null) {
    androidx.compose.runtime.SideEffect { if (theme != null) chat.cipherline.nativeapp.design.ClTheme.show(chat.cipherline.nativeapp.design.ClTheme.resolve(uniffi.cl_ffi.themeBuiltin(theme))) }
    var ids by remember { mutableStateOf<List<uniffi.cl_ffi.MyStickerFfi>?>(null) }
    LaunchedEffect(Unit) {
        ids = withContext(Dispatchers.IO) {
            val have = Core.engine.myStickers()
            if (have.isEmpty()) { runCatching { Core.engine.addMySticker("wave", bytes(WAVE)) }; runCatching { Core.engine.addMySticker("party", bytes(PARTY)) }; runCatching { Core.engine.addMySticker("hello_wide", bytes(WIDE)) } }
            Core.engine.myStickers()
        }
    }
    val mine = ids ?: run { Column(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {}; return }
    val zone = ZoneId.systemDefault(); val today = LocalDate.now()
    fun p(n: String) = mine.firstOrNull { it.name == n }
    fun personal(n: String) = p(n)?.let { "{\"source\":\"personal\",\"id\":\"${it.id}\",\"name\":\"${it.name}\",\"mime\":\"${it.mime}\",\"animated\":${it.animated}}" } ?: "null"
    val server = "{\"source\":\"server\",\"id\":\"0b8f3c1e-1111-4222-8333-444455556661\",\"name\":\"gone_fishing\",\"server_id\":\"0b8f3c1e-1111-4222-8333-444455556666\"}"
    when (screen) {
        "rows" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(top = 12.dp)) {
            @Composable fun r(m: MessageFfi, header: Boolean) = androidx.compose.runtime.key(m.id) {
                MessageRow(FeedItem.Row(m, header, false, m.id), zone, today, highlighted = false, arriving = false, interactive = false, onTap = {}, onDoubleTap = {}, onLongPress = {}, onReaction = { _, _ -> }, onQuote = {}, onRetry = {}, onDiscard = {}, onReply = {}, onSaveFile = {}, onOpenImage = {}, serverId = null)
            }
            r(row("m1", personal("wave"), "wave", false), true)
            r(row("m2", personal("party"), "party", true), true)
            r(row("m3", personal("hello_wide"), "hello_wide", false, replyTo = "Sticker: party"), true)
            r(row("m4", server, "gone_fishing", false), true)
            r(row("m5", null, "", true, text = "a plain message after the stickers"), true)
        }
        "picker" -> EmojiPickerSheet(serverId = null, onDismiss = {}, onSticker = {}, startTab = "sticker") { _, _ -> }
        "viewer" -> p("party")?.let { StickerSheet(uniffi.cl_ffi.StickerFfi("personal", it.id, it.name, null, it.animated)) {} }
        "card" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp)) { MyStickersCard() }
        "server" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding()) { ServerStickersTab("0b8f3c1e-1111-4222-8333-444455556666") }
    }
}
