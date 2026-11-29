package chat.cipherline.nativeapp.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch

/** The tab glyph for each category (emoji-mart's bar, as emoji). */
private val CATEGORY_GLYPH = mapOf(
    "frequent" to "🕘", "people" to "😀", "nature" to "🐻", "foods" to "🍔", "activity" to "⚽",
    "mine" to "⭐", "server" to "🗄️", "places" to "✈️", "objects" to "💡", "symbols" to "🔣", "flags" to "🏳️",
)

/** What a picked emoji hands back: a standard glyph, or a My Emoji's `<:name:id>` token. */
private fun pickValue(id: String, native: String, name: String) = if (native.isEmpty()) "<:$name:$id>" else native

/** A picked emoji as composer text: a My Emoji is typed as `:name:` (it goes out as its token). */
fun composerInsert(picked: String): String = PersonalEmojis.parseToken(picked)?.let { ":${it.first}: " } ?: picked
private val SKINS = listOf("👋", "👋🏻", "👋🏼", "👋🏽", "👋🏾", "👋🏿")

/**
 * Desktop's emoji picker (emoji-mart, `set="native"`, 8 per line, search focused, skin tones by
 * the search box, categories on a bottom bar). `onPick(id, glyph)`.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun EmojiPickerSheet(serverId: String? = null, onDismiss: () -> Unit, onGif: ((uniffi.cl_ffi.KlipyGifFfi) -> Unit)? = null, onGifFile: ((ByteArray, String, String) -> Unit)? = null, allowGifs: Boolean = true, onSticker: ((uniffi.cl_ffi.StickerTileFfi) -> Unit)? = null, startTab: String = "emoji", onPick: (String, String) -> Unit) {
    // Emoji and GIFs share one picker (owner, 2026-11-12); reactions get emoji only.
    var mode by remember { mutableStateOf(startTab) }
    var skin by remember { mutableStateOf(Core.engine.emojiSkin().toInt()) }
    // A server channel's picker has a "Server emojis" tab; ask for the list (cached) when opened.
    val v = PersonalEmojis.version.intValue
    // Pre-warm KLIPY trending (page 1 + its first previews) while the sheet slides up, so the GIFs tab opens already full.
    // The core makes no request of any kind unless the user opted in to GIF search.
    LaunchedEffect(Unit) { if (onGif != null && allowGifs) runCatching { withContext(Dispatchers.IO) { Core.engine.klipyPrefetch() } } }
    LaunchedEffect(serverId) { if (serverId != null) runCatching { withContext(Dispatchers.IO) { Core.engine.refreshServerEmojis(serverId) } } }
    // nav-android: the first frame takes the list a worker started reading at touch-down on the emoji button (EmojiPickerWarm.kt); a miss reads here as before.
    // A warmed list is re-read on a worker right away and replaced only if it changed since (a use recorded elsewhere, a server emoji).
    val warmed = remember(skin, serverId, v) { EmojiPickerWarm.peek(serverId, skin, v) }
    val categories0 = remember(skin, serverId, v) { warmed ?: Core.engine.emojiCategoriesFor(serverId).also { EmojiPickerWarm.put(serverId, skin, v, it) } }
    var fresher by remember(skin, serverId, v) { mutableStateOf<List<uniffi.cl_ffi.EmojiCategoryFfi>?>(null) }
    LaunchedEffect(skin, serverId, v) {
        if (warmed != null) withContext(Dispatchers.IO) { runCatching { Core.engine.emojiCategoriesFor(serverId) }.getOrNull()?.also { EmojiPickerWarm.put(serverId, skin, v, it) }?.takeIf { it != warmed } }?.let { fresher = it }
    }
    val categories = fresher ?: categories0
    // "Add" tiles: My Emojis always (disabled with its limit message when full, like desktop); this server's section only for people who may
    // manage its emojis (the server enforces; the tab permission is desktop's check).
    val context = androidx.compose.ui.platform.LocalContext.current
    val canAddServer = remember(serverId) { serverId != null && runCatching { Core.engine.srvAccess(serverId).tabEmojis }.getOrDefault(false) }
    val reload: () -> Unit = { PersonalEmojis.version.intValue = PersonalEmojis.version.intValue + 1 }
    val addMine = rememberEmojiAddFlow(null) { reload() }
    val addServer = rememberEmojiAddFlow(serverId) { reload() }
    var query by remember { mutableStateOf("") }
    var skinsOpen by remember { mutableStateOf(false) }
    val grid = rememberLazyGridState()
    androidx.compose.runtime.LaunchedEffect(grid) { ScrollTrace.watchDrags("emoji", grid.interactionSource) }
    val scope = rememberCoroutineScope()
    val results = remember(query, skin) { if (query.length >= 2) Core.engine.emojiSearchFor(serverId, query, 64u) else null }
    // Where each category's header sits in the grid (headers span the row).
    val headerIndex = remember(categories, canAddServer) {
        var i = 0
        categories.associate { c ->
            val at = i
            i += 1 + c.emojis.size + (if ((c.id == "mine" || (c.id == "server" && canAddServer))) 1 else 0) + (if (c.emojis.isEmpty() && (c.id == "mine" || c.id == "server")) 1 else 0)
            c.id to at
        }
    }
    // The picker closes ITSELF with its slide-down (ClSheet): a pick lands at once (the emoji is
    // in the composer / the reaction pops behind the sheet) and [onDismiss] runs once it has gone.
    // Callers must not hide it themselves from onPick / onGif — that removed it in one frame.
    chat.cipherline.nativeapp.design.ClSheet(onDismiss = onDismiss) { closer ->
        fun pick(id: String, glyph: String) = closer.act { Core.engine.recordEmojiUse(id); EmojiPickerWarm.used(serverId); onPick(id, glyph) }
        Column(Modifier.fillMaxWidth().navigationBarsPadding().height(500.dp)) {
            // Stickers (desktop has their own composer button; a phone has one sheet, so they are a third tab): only where a sticker can be sent.
            val tabs = listOfNotNull("emoji" to "Emoji", if (onGif != null && allowGifs) "gif" to "GIFs" else null, if (onSticker != null) "sticker" to "Stickers" else null)
            if (tabs.size > 1) Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                for ((id, label) in tabs) {
                    val on = mode == id
                    Box(Modifier.weight(1f).background(if (on) Cl.Colors.surface else Cl.Colors.deep, RoundedCornerShape(10.dp))
                        .border(1.dp, if (on) Cl.Colors.lume.copy(alpha = 0.4f) else Cl.Colors.border, RoundedCornerShape(10.dp))
                        .semantics { contentDescription = "$label tab" }
                        .clickable { mode = id }.padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                        ClText(label, Cl.Roles.bodyStrong, if (on) ClTone.Accent else ClTone.Secondary)
                    }
                }
            }
            if (mode == "sticker" && onSticker != null) {
                StickersTab(serverId) { t -> closer.act { onSticker(t) } }
                return@Column
            }
            if (mode == "gif" && onGif != null && allowGifs) {
                GifTab({ g -> closer.act { onGif(g) } }, onGifFile?.let { f -> { bytes: ByteArray, name: String, mime: String -> closer.act { f(bytes, name, mime) } } })
                return@Column
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val shape = RoundedCornerShape(12.dp)
                Row(Modifier.weight(1f).background(Cl.Colors.surface, shape).border(1.dp, Cl.Colors.border, shape).padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClIcon(ClIcons.Search, 16.dp, Cl.Colors.muted)
                    Box(Modifier.weight(1f)) {
                        if (query.isEmpty()) ClText("Search", Cl.Roles.body, ClTone.Tertiary)
                        BasicTextField(query, { query = it }, singleLine = true, textStyle = Cl.Roles.body.copy(color = Cl.Colors.text), cursorBrush = SolidColor(Cl.Colors.lume),
                            modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Search emoji" })
                    }
                }
                // Skin tone, next to the search box (desktop skinTonePosition="search").
                Box(Modifier.size(40.dp).background(Cl.Colors.surface, CircleShape).semantics { contentDescription = "Skin tone" }.clickable { skinsOpen = !skinsOpen }, contentAlignment = Alignment.Center) {
                    ClText(SKINS[skin], TextStyle(fontSize = 20.sp))
                }
            }
            if (skinsOpen) Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
                SKINS.forEachIndexed { i, s ->
                    Box(Modifier.size(40.dp).background(if (i == skin) Cl.Colors.lume.copy(alpha = 0.2f) else Cl.Colors.deep, CircleShape)
                        .semantics { contentDescription = "Skin tone ${i}" }
                        .clickable { skin = i; Core.engine.setEmojiSkin(i.toUInt()); skinsOpen = false }, contentAlignment = Alignment.Center) { ClText(s, TextStyle(fontSize = 22.sp)) }
                }
            }
            LazyVerticalGrid(GridCells.Fixed(8), state = grid, modifier = Modifier.weight(1f).padding(horizontal = 8.dp).scrollTracePointers()) {
                if (results != null) {
                    if (results.isEmpty()) item(span = { GridItemSpan(8) }) { ClText("No emoji found", Cl.Roles.body, ClTone.Tertiary, align = TextAlign.Center, modifier = Modifier.padding(24.dp)) }
                    items(results, key = { "s" + it.id }) { e -> Cell(serverId, e.id, e.native, e.name) { pick(e.id, pickValue(e.id, e.native, e.name)) } }
                } else for (c in categories) {
                    item(span = { GridItemSpan(8) }, key = "h" + c.id) {
                        ClText(c.label, Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(start = 4.dp, top = 10.dp, bottom = 4.dp))
                    }
                    if (c.id == "server" && c.emojis.isEmpty()) item(span = { GridItemSpan(8) }, key = "server-empty") {
                        Column(Modifier.padding(horizontal = 8.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            ClText("No server emojis here yet", Cl.Roles.bodyStrong, ClTone.Secondary)
                            ClText("Emojis added to this server show up here.", Cl.Roles.caption, ClTone.Tertiary)
                        }
                    }
                    if (c.id == "mine" && c.emojis.isEmpty()) item(span = { GridItemSpan(8) }, key = "mine-empty") {
                        Column(Modifier.padding(horizontal = 8.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            ClText("No emojis of your own yet", Cl.Roles.bodyStrong, ClTone.Secondary)
                            ClText("Tap + to add your own pictures.", Cl.Roles.caption, ClTone.Tertiary)
                        }
                    }
                    if (c.id == "mine" || (c.id == "server" && canAddServer)) item(key = "add-" + c.id) {
                        val mine = c.id == "mine"
                        val full = if (mine) c.emojis.size >= PersonalEmojis.LIBRARY_MAX else c.emojis.size >= 1000
                        AddTile(if (mine) "Add an emoji to My Emojis" else "Add an emoji to this server", dim = full) {
                            if (full) android.widget.Toast.makeText(context, if (mine) "My Emojis is full (${PersonalEmojis.LIBRARY_MAX}). Remove one to add another." else "This server has reached its maximum of 1,000 custom emojis. Remove one you no longer use to add another.", android.widget.Toast.LENGTH_LONG).show()
                            else if (mine) addMine() else addServer()
                        }
                    }
                    items(c.emojis, key = { c.id + it.id }) { e -> Cell(serverId, e.id, e.native, e.name.ifEmpty { e.id }) { pick(e.id, pickValue(e.id, e.native, e.name)) } }
                }
            }
            if (results == null) Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
                for (c in categories) {
                    Box(Modifier.size(36.dp).semantics { contentDescription = c.label }.clickable { scope.launch { grid.scrollToItem(headerIndex[c.id] ?: 0) } }, contentAlignment = Alignment.Center) {
                        ClText(CATEGORY_GLYPH[c.id] ?: "•", TextStyle(fontSize = 18.sp))
                    }
                }
            }
        }
    }
}

@Composable
private fun AddTile(label: String, dim: Boolean, onClick: () -> Unit) {
    Box(Modifier.aspectRatio(1f).padding(2.dp).background(Cl.Colors.deep, RoundedCornerShape(8.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(8.dp))
        .semantics { contentDescription = label }.clickable(onClick = onClick), contentAlignment = Alignment.Center) {
        ClIcon(ClIcons.Plus, 22.dp, if (dim) Cl.Colors.faint else Cl.Colors.lume)
    }
}

@Composable
private fun Cell(serverId: String?, id: String, glyph: String, name: String, onClick: () -> Unit) {
    Box(Modifier.aspectRatio(1f).padding(2.dp).background(Cl.Colors.deep, RoundedCornerShape(8.dp))
        .semantics { contentDescription = if (glyph.isEmpty()) ":$name:" else name }.clickable(onClick = onClick), contentAlignment = Alignment.Center) {
        if (glyph.isEmpty() && id.startsWith("p_")) PersonalEmojiImage(id, name, 30.dp)
        else if (glyph.isEmpty()) ServerEmojiImage(serverId, id, name, 30.dp)
        else ClText(glyph, TextStyle(fontSize = 26.sp, lineHeight = 30.sp))
    }
}

/** The `:query` autocomplete above the composer (desktop composer emoji suggestions). */
@Composable
fun EmojiSuggestions(draft: String, serverId: String? = null, serverName: String? = null, onPick: (Int, String, String) -> Unit) {
    val q = rememberIoKeyed(draft) { Core.engine.emojiOpenQuery(draft) } ?: return
    if (SuggestionGate.closed(draft, q.start.toInt())) return
    val hits = rememberIoKeyed(q.query, serverId) { Core.engine.emojiSearchFor(serverId, q.query, 8u) } ?: return
    if (hits.isEmpty()) return
    val shape = RoundedCornerShape(14.dp)
    // Capped and scrollable, so the open keyboard never pushes it off the screen.
    Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp).heightIn(max = 168.dp).background(Cl.Colors.raise, shape).border(1.dp, Cl.Colors.border, shape)
        .verticalScroll(androidx.compose.foundation.rememberScrollState()).padding(vertical = 6.dp)) {
        ClText("EMOJI MATCHING :${q.query}", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp))
        for (h in hits) {
            val custom = h.native.isEmpty()
            val personal = custom && h.id.startsWith("p_")
            Row(Modifier.fillMaxWidth().clickable {
                Core.engine.recordEmojiUse(h.id)
                EmojiPickerWarm.used(serverId)
                val glyph = if (custom) ":${h.name}: " else h.native
                val s = q.start.toInt()
                SuggestionGate.picked(draft.substring(0, s.coerceIn(0, draft.length)) + glyph, s, s + glyph.length)
                onPick(s, h.id, glyph)
            }.padding(horizontal = 14.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                if (personal) PersonalEmojiImage(h.id, h.name, 24.dp) else if (custom) ServerEmojiImage(serverId, h.id, h.name, 24.dp) else ClText(h.native, TextStyle(fontSize = 22.sp))
                ClText(":${h.shortcode}:", Cl.Roles.body, ClTone.Secondary, maxLines = 1, modifier = Modifier.weight(1f))
                // Desktop's hint column: "My Emojis" or the owning server's name (resolveCustomEmojiHint).
                if (custom) ClText(if (personal) "My Emojis" else serverName ?: "Custom", Cl.Roles.caption, ClTone.Tertiary, maxLines = 1)
            }
        }
    }
}
