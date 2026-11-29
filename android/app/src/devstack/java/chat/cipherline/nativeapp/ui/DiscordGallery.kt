package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import chat.cipherline.nativeapp.design.Cl
import uniffi.cl_ffi.ClaimAuthorFfi
import uniffi.cl_ffi.DiscordStatusFfi
import uniffi.cl_ffi.ImportedAuthorFfi
import uniffi.cl_ffi.MessageFfi
import java.time.LocalDate
import java.time.ZoneId

/**
 * DEV builds only (src/devstack): the Discord-claims screens from canned data, because the dev API does not have the Discord routes
 * (docs/handoff/discord-claims.md). `adb shell am start -n chat.cipherline.app/chat.cipherline.nativeapp.MainActivity --es page discord --es screen rows`
 * screens: rows | settings | settings-unlinked | settings-waiting | settings-moved | claim | claim-auto | card | moved
 */
private fun author(claimed: Boolean = false, source: String? = null, n: UInt = 1234u) = ClaimAuthorFfi(
    authorId = "11111111-2222-4333-8444-555555555555", serverId = "srv", serverName = "Pixel Guild", claimed = claimed, claimSource = source,
    messageCount = n, countLabel = if (n == 1u) "1 message" else "1,234 messages", importer = "@admin#0007", importedAt = "2026-11-21T10:00:00Z", member = true)

private fun imported(name: String, suffix: String? = null, claimed: String? = null, ref: String = "11111111-2222-4333-8444-555555555555") = ImportedAuthorFfi(
    authorRef = ref, kind = "user", claimedUserId = claimed, name = name, suffix = suffix, username = "nelly_92", avatar = null,
    originalTs = "2024-03-01T10:00:00.000Z", edited = false, initial = name.take(1).uppercase(), hue = (ref.hashCode().toUInt() % 360u), importerUserId = "importer")

private fun row(id: String, body: String, authorName: String, authorUserId: String?, imp: ImportedAuthorFfi?, shownAt: String, key: String, mine: Boolean = false) = MessageFfi(
    cardStyle = null, card = null, saved = false, saveGlyph = false, pinned = false, seen = false, inviteCode = null, safety = null, embeds = emptyList(), hideText = false,
    klipy = null, expiresAtMs = null, attachment = null, call = null, systemText = null, systemTint = "none", authorName = authorName, replyToAuthor = null,
    replyToSnippet = null, replyToTargetId = null, replyToState = "", isMine = mine, edited = false, id = id, conversationId = "ch", authorKey = key, shownAt = shownAt,
    imported = imp, authorUserId = authorUserId, kind = "text", contentJson = "{\"type\":\"text\"}", bodyText = body, bodyRaw = body, sentAt = "2026-11-21T10:00:00.000Z",
    orderAt = "2026-11-21T10:00:00.000Z", status = "received", placeholder = false, replyToId = null, reactions = emptyList())

@Composable
fun DiscordGallery(screen: String, theme: String? = null) {
    // `--es theme light|dark|hc-light…`: put a built-in theme on screen (dev gallery only)
    androidx.compose.runtime.SideEffect { if (theme != null) chat.cipherline.nativeapp.design.ClTheme.show(chat.cipherline.nativeapp.design.ClTheme.resolve(uniffi.cl_ffi.themeBuiltin(theme))) }
    val zone = ZoneId.systemDefault(); val today = LocalDate.now()
    val a = "11111111-2222-4333-8444-555555555555"; val b = "66666666-2222-4333-8444-555555555555"
    when (screen) {
        "rows" -> Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(top = 12.dp)) {
            @Composable fun r(m: MessageFfi, header: Boolean) = androidx.compose.runtime.key(m.id) {
                MessageRow(FeedItem.Row(m, header, false, m.id), zone, today, highlighted = false, arriving = false, interactive = false, onTap = {}, onDoubleTap = {}, onLongPress = {}, onReaction = { _, _ -> }, onQuote = {}, onRetry = {}, onDiscard = {}, onReply = {}, onSaveFile = {}, onOpenImage = {}, serverId = "srv")
            }
            // an unclaimed imported author, two consecutive rows (grouped), then another imported author with a handle (a collision)
            r(row("i1", "Anyone up for a raid tonight?", "Nelly", null, imported("Nelly"), "2024-03-01T10:00:00.000Z", "import:$a"), true)
            r(row("i2", "I can tank if someone brings a healer.", "Nelly", null, imported("Nelly"), "2024-03-01T10:00:20.000Z", "import:$a"), false)
            r(row("i3", "count me in", "Bob", null, imported("Bob", suffix = "@bob_old", ref = b), "2024-03-01T10:01:00.000Z", "import:$b"), true)
            // the same Discord person once CLAIMED: shows exactly as the Cipherline user
            r(row("c1", "Back on Cipherline now, hello again.", "Cat", "u3", imported("Nelly", claimed = "u3"), "2024-03-02T09:00:00.000Z", "import:$a"), true)
            // an ordinary message of the importer carrying a forged block: no imported view at all
            r(row("f1", "I am Nelly (forged block, ignored)", "Dawson", "u9", null, "2026-11-21T10:05:00.000Z", "u9"), true)
        }
        "settings", "settings-unlinked", "settings-waiting", "settings-moved" -> {
            val s = when (screen) {
                "settings" -> DiscordStatusFfi(available = true, linked = true, autoClaim = true, verifiedAt = "2026-11-21T10:00:00Z", movedAwayAt = null)
                "settings-moved" -> DiscordStatusFfi(available = true, linked = false, autoClaim = true, verifiedAt = null, movedAwayAt = "2026-11-21T10:00:00Z")
                else -> DiscordStatusFfi(available = true, linked = false, autoClaim = true, verifiedAt = null, movedAwayAt = null)
            }
            DiscordLink.status = s
            DiscordLink.waitingSince = if (screen == "settings-waiting") System.currentTimeMillis() else null
            Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).statusBarsPadding().verticalScroll(rememberScrollState()).padding(16.dp)) {
                DiscordCard(previewClaims = listOf(author(claimed = true, source = "auto"), author(n = 7u).copy(serverName = "Retro Club", authorId = b)))
            }
        }
        "claim" -> DiscordClaimSheet(author(), "claim", onDone = {})
        "claim-auto" -> DiscordClaimSheet(author(claimed = true, source = "auto", n = 1u), "auto", onDone = {})
        "card" -> ImportedAuthorSheet(imported("Nelly"), "srv", onClose = {})
        "moved" -> DiscordMovedNoticePreview()
    }
}
