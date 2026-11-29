package chat.cipherline.nativeapp.ui

import chat.cipherline.nativeapp.design.readableNameColor
import chat.cipherline.nativeapp.design.bright
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.text.withStyle
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.withLink
import androidx.compose.ui.input.key.isShiftPressed
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import chat.cipherline.nativeapp.design.PushPage
import chat.cipherline.nativeapp.design.popIn
import chat.cipherline.nativeapp.design.rememberPageOpener
import chat.cipherline.nativeapp.design.swipeToOpen
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalViewConfiguration
import androidx.compose.ui.platform.ViewConfiguration
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import chat.cipherline.nativeapp.design.ClTypingDots
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.em
import androidx.compose.foundation.text.appendInlineContent
import androidx.compose.ui.window.Dialog
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClAvatar
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.ClTopBar
import chat.cipherline.nativeapp.design.LocalReduceMotion
import chat.cipherline.nativeapp.design.rn
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.cl_ffi.ConversationFfi
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.MessageFfi
import java.time.LocalDate
import java.time.ZoneId

private sealed interface Mode {
    data object None : Mode
    data class Reply(val m: MessageFfi) : Mode
    data class Edit(val m: MessageFfi, val draftBefore: String) : Mode
}

private const val PAGE = 120
/** speed round: how long after the open the rest of the page is read (the push is ~300-470 ms; growth must not share a frame with it). */
private const val GROW_AFTER_MS = 600L
/** channel-blank: how long a channel open waits for the key pull before it fetches history anyway (see the open effect). */
internal const val KEY_FIRST_MS = 2_000L
private val QUICK_REACTIONS = listOf("👍", "❤️", "😂", "🎉")

/**
 * The DM / group thread — docs/inventory/chat-thread.md is the checklist this implements.
 * Reads come straight from the local database (instant open); the feed is bottom-anchored
 * (reverse layout) and follows new messages only while you are at the bottom.
 */
@OptIn(ExperimentalLayoutApi::class, ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun ThreadScreen(conversation: ConversationFfi, serverId: String? = null, serverName: String? = null, onBack: () -> Unit) {
    chat.cipherline.nativeapp.core.RecompProbe("ThreadScreen")
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val clipboard = LocalClipboardManager.current
    val focus = LocalFocusManager.current
    val reduce = LocalReduceMotion.current
    val density = LocalDensity.current
    val zone = remember { ZoneId.systemDefault() }
    val today = remember { LocalDate.now(zone) }

    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    // Coming back to an open thread reads what arrived meanwhile.
    androidx.lifecycle.compose.LifecycleResumeEffect(conversation.id) {
        scope.launch(Dispatchers.IO) { Core.engine.markRead(conversation.id) }
        // No banner for the conversation on screen; the one already up goes away.
        chat.cipherline.nativeapp.core.Push.activeConversation = conversation.id
        chat.cipherline.nativeapp.core.Push.dismiss(context, conversation.id)
        onPauseOrDispose { if (chat.cipherline.nativeapp.core.Push.activeConversation == conversation.id) chat.cipherline.nativeapp.core.Push.activeConversation = null }
    }
    // The newest page is read up front (a local DB read) so the thread slides in with its
    // messages already laid out instead of filling in after the push.
    // speed round: the first frame comes from a memory seed (ThreadPrefetch: warmed on press-down of the row, or for the rows on screen once Home is idle) --
    // the newest 20 rows (desktop's first window) plus the composer gates, draft, permissions and colours -- a map lookup, never a core call on the main
    // thread. A miss (no warm in time) joins the running read or reads once on a worker below; the page then fills a few ms after the push, as the
    // existing network states do. The rest of the old 120-row page is read after the slide and merged ABOVE the reader (`grow`, below).
    val seed = remember(conversation.id) { ThreadPrefetch.take(conversation.id) }
    val messagePage = remember(conversation.id) { seed?.page ?: MessagePage() } // perf-2: remembers each shown row's stamp, so a reload reads only what changed
    val messages = remember { mutableStateListOf<MessageFfi>().apply { if (seed != null) addAll(seed.rows) } }
    // True once the first local read has landed (seeded: already). Until then an empty list is "not read yet", never "No messages yet".
    var firstReadDone by remember { mutableStateOf(seed != null) }
    // False while the list is the 20-row first window: the older-page loader waits for the growth read (it would otherwise fetch the same rows twice).
    var grown by remember { mutableStateOf(false) }
    // speed round marks (dev builds, tag CLPERFA): rows in the FIRST body, and the first frame after it.
    remember(conversation.id) { chat.cipherline.nativeapp.core.PerfMarks.after("thread.first-body", "rows=${messages.size}") }
    LaunchedEffect(conversation.id) { androidx.compose.runtime.withFrameNanos { }; chat.cipherline.nativeapp.core.PerfMarks.after("thread.first-frame", "rows=${messages.size}") }
    // Channel "Save for me" (desktop handlePersonalChannelSave / withPersonalChannelSaves): a save
    // made on another of your devices reads as saved here; toggling records the synced bookmark
    // (which is also the keep-forever retention save).
    // perf (small-ui): the saved-id reads run on IO (they were UI-thread engine calls, up to 26 ms, on every chat open / change event).
    val savedScope = rememberCoroutineScope()
    var chanSaved by remember { mutableStateOf<Set<String>>(emptySet()) }
    fun refreshChanSaved() { if (serverId != null) savedScope.launch { chanSaved = withContext(Dispatchers.IO) { Core.engine.channelSavedIds(conversation.id).toSet() } } }
    LaunchedEffect(conversation.id) { refreshChanSaved() }
    fun toggleSave(m: MessageFfi) {
        if (serverId != null) { runCatching { Core.engine.setChannelSaved(conversation.id, m.id, !m.saved) }; refreshChanSaved() }
        else runCatching { Core.engine.setSaved(m.id, !m.saved) }
    }
    var reachedStart by remember { mutableStateOf(false) }
    var mode by remember { mutableStateOf<Mode>(Mode.None) }
    var draft by remember { mutableStateOf(seed?.draft ?: "") }
    // The saved draft is read on a worker on a miss; the persistence below must not write the (still empty) box over it meanwhile.
    var draftLoaded by remember { mutableStateOf(seed != null) }
    // The composer's "^" panel: formatting tools + attach actions (ComposerPanel.kt), and the message font.
    val fmtPanel = remember(conversation.id) { ComposerFormatState() }
    val mentionPicks = remember { androidx.compose.runtime.mutableStateListOf<uniffi.cl_ffi.MentionableFfi>() }
    DraftPersistence(conversation.id, draft, mode is Mode.Edit, (mode as? Mode.Edit)?.draftBefore ?: "", ready = draftLoaded)
    CallRowsRefresher(conversation.id, messages.any { it.call?.state == "active" })
    // Who can be @-mentioned here: the other person, the group's members (never you), or in a
    // server channel: @everyone / @here (with the permission), mentionable roles, then members.
    var mentionable by remember(conversation.id) { mutableStateOf<List<uniffi.cl_ffi.MentionableFfi>>(emptyList()) }
    LaunchedEffect(conversation.id) {
        val me = Core.me
        if (serverId != null) {
            // (speed round: every core read here is on a worker -- they were main-thread calls in the open's first frames.)
            mentionable = withContext(Dispatchers.IO) { Core.engine.mentionables(serverId, conversation.id) }
            runCatching { Core.engine.refreshRoster(serverId) }
            RosterTick.v++
            mentionable = withContext(Dispatchers.IO) { Core.engine.mentionables(serverId, conversation.id) }
            return@LaunchedEffect
        }
        mentionable = withContext(Dispatchers.IO) { when {
            conversation.kind == "group" -> runCatching { Core.engine.groupMembers(conversation.id) }.getOrDefault(emptyList())
                .filter { it.userId != me }.map { uniffi.cl_ffi.MentionableFfi("user", it.userId, it.username, null) }
            conversation.otherUserId != null -> listOf(uniffi.cl_ffi.MentionableFfi("user", conversation.otherUserId!!, Core.engine.userName(conversation.otherUserId!!) ?: conversation.title ?: "them", null))
            else -> emptyList()
        } }
    }
    // Your permissions in this channel (0 = unknown, treated as allowed; the server enforces).
    var perms by remember(conversation.id) { mutableStateOf(seed?.perms ?: 0uL) }
    val gatesState = rememberComposerGates(conversation.id, seed?.gates)
    val gates = gatesState.gates
    val gatesKnown = gatesState.known
    // Link previews being built for the message in the composer (docs/handoff/embeds-send.md): chips above the field, built on this phone, sent inside the encrypted message.
    val linkPreviews = rememberLinkPreviews(draft, conversation.id, gates.canEmbed)
    // msg-styles: may a card style be put on a message here (desktop cardStylePostingGate; the server enforces it too)?
    var canStyle by remember(conversation.id) { mutableStateOf(seed?.canStyle ?: false) }
    LaunchedEffect(conversation.id, gates) { if (seed == null || gates != seed.gates) canStyle = withContext(Dispatchers.IO) { runCatching { Core.engine.canStyleMessages(conversation.id) }.getOrDefault(false) } }
    // The card-style picker: for the message being written ("") or to restyle a sent message (its id).
    var cardPickerFor by remember { mutableStateOf<String?>(null) }
    val caret = remember { ComposerCaret() }
    val channelColors = rememberChannelColors(serverId, seed?.colors)
    var everyoneAsk by remember { mutableStateOf<uniffi.cl_ffi.EveryoneAskFfi?>(null) }
    var reportFor by remember { mutableStateOf<MessageFfi?>(null) }
    var importedSheetFor by remember { mutableStateOf<MessageFfi?>(null) }   // discord-claims: "About this author" from the message menu
    var gaps by remember(conversation.id) { mutableStateOf(emptyList<uniffi.cl_ffi.HistoryGapFfi>()) }
    var channelInfo by remember { mutableStateOf(false) }
    var topicOpen by remember { mutableStateOf(false) }
    var topicVersion by remember { mutableStateOf(0) }
    val canAttach = gates.canAttach
    val canPinHere = serverId != null && (perms and MANAGE_MESSAGES) != 0uL
    val canSaveToServer = serverId != null && (perms and SAVE_MESSAGES) != 0uL
    var serverSaved by remember { mutableStateOf<Set<String>>(emptySet()) }
    fun refreshServerSaved() { if (serverId != null) savedScope.launch { serverSaved = withContext(Dispatchers.IO) { Core.engine.channelServerSavedIds(conversation.id).toSet() } } }
    // Desktop's typing signal: start while composing (throttled in the core), stop after 3 s
    // idle, on send (the draft empties) and on leaving. DMs, groups and server channels (desktop
    // sends it for any active chat; the server scopes it to who can see the channel).
    run {
        LaunchedEffect(draft) {
            if (draft.isBlank()) { withContext(Dispatchers.IO) { Core.engine.setTyping(conversation.id, false) }; return@LaunchedEffect }
            withContext(Dispatchers.IO) { Core.engine.setTyping(conversation.id, true) }
            kotlinx.coroutines.delay(3_000)
            withContext(Dispatchers.IO) { Core.engine.setTyping(conversation.id, false) }
        }
        androidx.compose.runtime.DisposableEffect(conversation.id) { onDispose { Core.engine.setTyping(conversation.id, false) } }
    }
    var sheetFor by remember { mutableStateOf<MessageFfi?>(null) }
    var sheetTopY by remember { mutableStateOf(Float.NaN) }   // window y of the open actions sheet's top edge
    var feedBottomY by remember { mutableStateOf(0f) }        // window y of the feed's bottom edge
    var lastFeedHeight by remember { mutableStateOf(0) }
    val resizeDeltas = remember { kotlinx.coroutines.channels.Channel<Float>(kotlinx.coroutines.channels.Channel.UNLIMITED) }
    var selecting by remember { mutableStateOf<MessageFfi?>(null) }
    var confirmDelete by remember { mutableStateOf<MessageFfi?>(null) }
    var confirmRemoveEmbed by remember { mutableStateOf<Pair<MessageFfi, String>?>(null) }
    var highlight by remember { mutableStateOf<String?>(null) }
    val arriving = remember { mutableStateListOf<String>() }
    var stickPending by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()
    val composerFocus = remember { FocusRequester() }
    val keyboardController = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
    val staged = remember { mutableStateListOf<StagedFile>() }
    var lightbox by remember { mutableStateOf<Pair<MessageFfi, android.graphics.Bitmap>?>(null) }
    var confirmExecutable by remember { mutableStateOf<MessageFfi?>(null) }
    var savingFor by remember { mutableStateOf<MessageFfi?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }
    // A server-side channel action (pin / save to server): errors show in the notice line.
    suspend fun serverAction(block: suspend () -> Unit) {
        runCatching { block() }.onFailure { notice = it.message ?: "Couldn’t do that." }
        refreshServerSaved()
    }
    var groupSettings by remember { mutableStateOf(false) }
    var info by remember { mutableStateOf(false) }
    val infoOpener = rememberPageOpener { info = true }
    val channelInfoOpener = rememberPageOpener { channelInfo = true }
    // Pre-compose the info page once the thread has settled, so a swipe-to-open does not pay its first composition mid-gesture
    // (design/PageStack.kt warm layer: off-screen, no Back / a11y / focus / gestures).
    LaunchedEffect(conversation.id) { delay(1500); if (serverId != null) channelInfoOpener.warm = true else if (conversation.kind == "dm" || conversation.kind == "group") infoOpener.warm = true }
    // A DM with someone who is no longer a friend (re-checked when friends change).
    var frozen by remember { mutableStateOf(seed?.frozen ?: false) }
    // A seed miss: whether this DM is frozen is not read yet, so nothing may be posted (the composer is held) until it is.
    var frozenKnown by remember { mutableStateOf(seed != null) }
    LaunchedEffect(conversation.id) { DelightPools.resetUploadStreak() }
    LaunchedEffect(conversation.id) {
        if (seed == null) { frozen = withContext(Dispatchers.IO) { devSlowRead(); Core.engine.dmFrozen(conversation.id) }; frozenKnown = true }
        Core.events.collect { e -> if (e is EngineEventFfi.FriendsChanged) frozen = withContext(Dispatchers.IO) { Core.engine.dmFrozen(conversation.id) } }
    }
    var emojiPicker by remember { mutableStateOf(false) }
    // The composer (and its GIF button) is on screen: keep KLIPY trending warm (a no-op, no request, unless opted in; the core re-fetches at most every 10 min).
    LaunchedEffect(Unit) { runCatching { withContext(Dispatchers.IO) { Core.engine.klipyPrefetch() } } }
    var reactPicker by remember { mutableStateOf<MessageFfi?>(null) }
    var infoVersion by remember { mutableStateOf(0) }
    // The page was opened with a snapshot of the conversation; a rename / member change made from its own settings must show without leaving it.
    // perf-1: ONE row, read on IO (it was the whole `conversations()` list on the UI thread, ~25-50 ms, re-run for every message arriving in this chat); `conversation` until it lands.
    val liveConversation = rememberIo(conversation.id, infoVersion, groupSettings) { Core.engine.conversation(conversation.id) } ?: conversation
    var leaving by remember { mutableStateOf(false) }

    // A20: save through the system picker under the sanitized filename; the core decrypts into it.
    val saveLauncher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        val m = savingFor ?: return@rememberLauncherForActivityResult
        savingFor = null
        val uri = res.data?.data ?: return@rememberLauncherForActivityResult
        scope.launch {
            notice = runCatching {
                val bytes = Core.engine.fetchMedia(m.id)
                withContext(Dispatchers.IO) { context.contentResolver.openOutputStream(uri)!!.use { it.write(bytes) } }
                "Saved ${m.attachment?.filename ?: "file"}"
            }.getOrElse { "Couldn’t save the file. ${it.message?.removePrefix("Failed: ") ?: ""}".trim() }
        }
    }
    fun startSave(m: MessageFfi, confirmed: Boolean = false) {
        val a = m.attachment ?: return
        if (a.executable && !confirmed) { confirmExecutable = m; return }
        savingFor = m
        saveLauncher.launch(
            android.content.Intent(android.content.Intent.ACTION_CREATE_DOCUMENT)
                .addCategory(android.content.Intent.CATEGORY_OPENABLE)
                .setType(a.mime.ifBlank { "application/octet-stream" })
                .putExtra(android.content.Intent.EXTRA_TITLE, a.filename),
        )
    }
    fun copyImage(m: MessageFfi) {
        scope.launch {
            runCatching {
                val bytes = Core.engine.fetchMedia(m.id)
                val uri = withContext(Dispatchers.IO) { shareUri(context, m.attachment?.filename ?: "image", bytes) }
                val cm = context.getSystemService(android.content.ClipboardManager::class.java)
                cm.setPrimaryClip(android.content.ClipData.newUri(context.contentResolver, "Image", uri))
            }.onFailure { notice = "Couldn’t copy the image." }
        }
    }
    fun stageUris(uris: List<android.net.Uri>) {
        scope.launch {
            val picked = withContext(Dispatchers.IO) { uris.map { stagedFrom(context, it) } }
            // Per-tier size limit with desktop's copy (free 100 MB, paid 2 GB).
            val v = uniffi.cl_ffi.filterUploads(picked.map { it.name }, picked.map { it.size.toULong() }, Core.engine.isPaid())
            v.message?.let { notice = it; if (!Core.engine.isPaid()) Billing.promptUpgrade("upload") }
            staged.addAll(v.ok.map { picked[it.toInt()] })
        }
    }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.GetMultipleContents()) { uris -> stageUris(uris) }
    val mediaPicker = rememberLauncherForActivityResult(ActivityResultContracts.PickMultipleVisualMedia(10)) { uris -> stageUris(uris) }

    // The paperclip menu (files / camera) and anything the system share sheet handed us for this chat.
    var attachMenu by remember { mutableStateOf(false) }
    val camera = rememberCameraCapture { uri -> scope.launch { staged.add(withContext(Dispatchers.IO) { stagedFrom(context, uri) }) } }
    // Everything the paperclip sheet had, now the "^" panel's attach row (ComposerPanel.kt).
    val attachActions = AttachActions(
        onFiles = { picker.launch("*/*") }, onCamera = camera,
        onMedia = { mediaPicker.launch(androidx.activity.result.PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)) },
        onPasteImage = if (fmtPanel.open && clipboardHasImage(context)) ({
            scope.launch { staged.addAll(withContext(Dispatchers.IO) { clipboardImages(context).map { stagedFrom(context, it) } }) }
        }) else null,
    )
    if (attachMenu) AttachMenu(
        onFiles = { picker.launch("*/*") }, onCamera = camera, onDismiss = { attachMenu = false },
        onMedia = { mediaPicker.launch(androidx.activity.result.PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageAndVideo)) },
        onPasteImage = if (clipboardHasImage(context)) ({
            scope.launch { staged.addAll(withContext(Dispatchers.IO) { clipboardImages(context).map { stagedFrom(context, it) } }) }
        }) else null,
    )

    // ONE threshold for "at the bottom": max(64 pt, 15 % of the viewport) — drives the pill and follow.
    val atBottom by remember {
        derivedStateOf {
            val viewport = listState.layoutInfo.viewportSize.height
            val threshold = maxOf(with(density) { 64.dp.toPx() }, viewport * 0.15f)
            listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset <= threshold
        }
    }

    // "User holds": once a finger has dragged the feed, nothing programmatic may move it (new
    // messages, read updates, sync) until the user is back at the bottom or taps jump-to-latest /
    // sends. Without it, a fling started inside the "at bottom" zone was cancelled by reload()'s
    // animateScrollToItem(0) — the "scrolls for a split second, then stops" bug.
    var userHold by remember(conversation.id) { mutableStateOf(false) }
    val fingerDown = remember { mutableStateOf(false) }
    var followPending by remember { mutableStateOf(false) } // a follow skipped because a finger was down
    LaunchedEffect(listState) {
        listState.interactionSource.interactions.collect { if (it is androidx.compose.foundation.interaction.DragInteraction.Start) userHold = true }
    }
    LaunchedEffect(listState) {
        androidx.compose.runtime.snapshotFlow { listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset <= 8 && !listState.isScrollInProgress }
            .collect { settledAtBottom -> if (settledAtBottom) userHold = false }
    }
    // A new message arrived while a finger was down on the feed at the bottom: follow once it lifts (if still there).
    LaunchedEffect(Unit) {
        androidx.compose.runtime.snapshotFlow { fingerDown.value }.collect { down ->
            if (!down && followPending) {
                kotlinx.coroutines.delay(60)
                followPending = false
                if (!userHold && !listState.isScrollInProgress && atBottom) { ScrollTrace.prog("follow-after-touch", listState); if (reduce) listState.scrollToItem(0) else listState.animateScrollToItem(0) }
            }
        }
    }
    // Long-press → the actions sheet rises over the lower part of the feed: a message under it is scrolled
    // up until its bottom edge clears the sheet (the user asked for that message, so this move is theirs).
    LaunchedEffect(sheetFor?.id, sheetTopY) {
        val id = sheetFor?.id ?: run { sheetTopY = Float.NaN; return@LaunchedEffect }
        if (sheetTopY.isNaN()) return@LaunchedEffect
        kotlinx.coroutines.delay(220) // the sheet is still rising: act once its top edge has settled (a changing sheetTopY restarts this)
        val overlap = feedBottomY - sheetTopY
        if (overlap <= 0f) return@LaunchedEffect
        val info = listState.layoutInfo.visibleItemsInfo.firstOrNull { it.key == id } ?: return@LaunchedEffect
        val margin = with(density) { 12.dp.toPx() }
        // reverseLayout: item.offset grows upward from the feed's bottom edge.
        // ...but never past the point where the message's own top would leave the feed.
        val room = (listState.layoutInfo.viewportSize.height - info.offset - info.size).toFloat().coerceAtLeast(0f)
        // No room above a tall sheet: its header already shows the message, so leave the feed alone.
        val freeAboveSheet = sheetTopY - (feedBottomY - listState.layoutInfo.viewportSize.height)
        if (freeAboveSheet < info.size + margin) return@LaunchedEffect
        val need = minOf(overlap + margin - info.offset, room)
        if (need > 0f) { userHold = true; ScrollTrace.prog("sheet-reveal need=${need.toInt()}", listState); listState.animateScrollBy(-need) }
    }
    LaunchedEffect(Unit) {
        for (d in resizeDeltas) {
            if (listState.isScrollInProgress || fingerDown.value) continue
            ScrollTrace.prog("viewport-resize d=${d.toInt()}", listState)
            listState.scrollBy(d)
        }
    }
    // Scroll trace (adb shell setprop log.tag.CLSCROLL DEBUG): one line per frame + every programmatic move.
    LaunchedEffect(listState) { ScrollTrace.watch(listState) }
    LaunchedEffect(listState) { ScrollTrace.watchDrags(listState) }

    // scroll-fix-2: read by picture rows (Attachments.kt) to dwell before starting a download while the list is moving.
    val feedScrolling = remember { androidx.compose.runtime.derivedStateOf { listState.isScrollInProgress } }

    suspend fun reload() {
        val known = messages.map { it.id }.toHashSet()
        val held = messages.toList()
        // scroll-fix-2: the window starts at the oldest row the screen holds, so an arrival / edit / reaction / delete never drops or shifts a row the reader is looking at.
        val newest = withContext(Dispatchers.IO) { messagePage.readWindow(conversation.id, held) { id -> Core.engine.messageDepth(conversation.id, id)?.toInt() } }
        // scroll-perf: an arrival composes at once, with nothing warmed for it: do its core calls now, off the main thread, before the row is handed to the list.
        withContext(Dispatchers.Default) { val ctx = context.applicationContext; val me = Core.me; for (m in newest.takeLast(40)) RowWarm.warmRow(m, me, serverId, ctx, channelColors.role) }
        // Others' new messages and your own sends both arrive with the drift.
        if (known.isNotEmpty()) newest.filter { it.id !in known }.forEach { arriving += it.id }
        val canFollow = ScrollTrace.legacy() || (!userHold && !listState.isScrollInProgress && !fingerDown.value)
        if (atBottom && !canFollow && !userHold && !stickPending) followPending = true
        val follow = (atBottom && canFollow) || stickPending
        messages.clear(); messages.addAll(newest); messagePage.retain(newest)
        if (serverId != null) {
            gaps = withContext(Dispatchers.IO) { Core.engine.channelGaps(conversation.id) }
            reachedStart = withContext(Dispatchers.IO) { Core.engine.channelReachesStart(conversation.id) }
        }
        if (follow) {
            // Read only while the user can see it (desktop gates on window focus).
            if (lifecycle.currentState.isAtLeast(androidx.lifecycle.Lifecycle.State.RESUMED)) withContext(Dispatchers.IO) { Core.engine.markRead(conversation.id) }
            stickPending = false
            // Never while a finger is on the feed: an animated scroll steals the user's drag (the reverse list already
            // keeps the newest row at the bottom; an arrival during a gesture needs no help).
            if (!fingerDown.value) {
                ScrollTrace.prog("reload-follow", listState)
                if (reduce) listState.scrollToItem(0) else listState.animateScrollToItem(0)
            }
        }
    }

    // SRV-089: the channel's first key pull + history fetch is in flight (the whole-pane key wait holds off while it heals cached placeholders).
    var keyWaitLoading by remember(conversation.id) { mutableStateOf(serverId != null && !ChannelSyncMemo.has(conversation.id) && (seed?.rows?.isEmpty() ?: true)) }
    val keyWait = rememberKeyWaitPane(conversation.id, serverId != null, keyWaitLoading)
    LaunchedEffect(conversation.id) {
        if (seed == null) {
            // A miss: join the running warm (press-down / idle) or read the first window once, off the main thread. The page shows nothing wrong meanwhile
            // (`firstReadDone` keeps the empty copy away); the draft is applied before its persistence is enabled.
            val s = ThreadPrefetch.await(conversation.id, serverId)
            if (messages.isEmpty()) messages.addAll(s.rows)
            if (draft.isEmpty()) draft = s.draft
            perms = s.perms
            frozen = s.frozen
            frozenKnown = true
            draftLoaded = true
            firstReadDone = true
        }
        chat.cipherline.nativeapp.core.PerfMarks.after("thread.rows-in-list", "rows=${messages.size} seeded=${seed != null}")
        // Desktop's anchored window, grown after the slide: the page opened on the newest 20 rows; the rest of the old 120-row page comes in above them once the
        // push has settled (read on a worker, inserted at the OLD end of the reverse list so nothing the reader sees moves).
        launch {
            if (messages.size >= ThreadPrefetch.WINDOW) {
                delay(GROW_AFTER_MS)
                val first = messages.firstOrNull()
                if (first != null) {
                    val older = withContext(Dispatchers.IO) { messagePage.read(conversation.id, first.orderAt, (PAGE - messages.size).coerceAtLeast(1).toUInt(), emptyList()) }
                    if (older.isNotEmpty() && messages.firstOrNull()?.id == first.id) messages.addAll(0, older)
                    chat.cipherline.nativeapp.core.PerfMarks.after("thread.grown", "+${older.size} rows")
                }
            }
            // join-history (owner 2026-11-28: "the first channel I opened doesn't have any of the past messages in it and they don't load"):
            // a server channel keeps a page or two on the phone (the server's page is 100 rows, PAGE is 120), so "fewer rows than PAGE" never
            // meant its start: a channel opened for the first time said "This is the beginning of #channel" over its first page and the
            // scroll-up loader never ran. The core's history coverage is the one that knows.
            reachedStart = if (serverId == null) messages.size < PAGE else withContext(Dispatchers.IO) { Core.engine.channelReachesStart(conversation.id) }
            grown = true
        }
        if (ScrollTrace.legacy() || !userHold) listState.scrollToItem(0) // always open at the newest message (unless the user already moved it)
        withContext(Dispatchers.IO) { Core.engine.markRead(conversation.id) }
        if (serverId != null) {
            // A server channel: keys first (they may have arrived while away), then history. channel-blank: but never more than
            // KEY_FIRST_MS behind the key pull. A fresh sign-in's pull can take a minute (hundreds of envelopes, or another pull
            // holding the server's pull lock) and the thread sat blank until it ended; the page that lands first heals by itself
            // when the keys install (heal_channel_placeholders + the ChannelKeysChanged re-sync below).
            launch {
                val pull = launch { runCatching { Core.engine.pullChannelKeys(serverId) } }
                awaitAtMost(KEY_FIRST_MS, pull)   // stops waiting; the pull itself runs on
                runCatching { Core.engine.syncChannel(serverId, conversation.id, null) }
                // Read what the fetch stored BEFORE the loading flag drops: the event-driven reload comes a beat later, and between
                // the two the thread said "#channel is empty" for a page that had just arrived (seen on the base build).
                if (messages.isEmpty()) runCatching { reload() }
                reachedStart = withContext(Dispatchers.IO) { runCatching { Core.engine.channelReachesStart(conversation.id) }.getOrDefault(false) }
                keyWaitLoading = false
                ChannelSyncMemo.remember(conversation.id)
            }
            launch { runCatching { Core.engine.refreshChannelPins(conversation.id) }; refreshServerSaved() }
        } else {
            launch { runCatching { Core.engine.refreshMembers(conversation.id) } }
        }
        // perf-2: events only MARK the thread dirty; one worker reloads, so a burst (a message and its delivery / media / reaction events, a history
        // drain) is one read, and the collector below drains the 64-slot event buffer instead of waiting behind each reload (a slow collector
        // makes `Core.events` drop events). The first event after quiet reloads after LEAD_MS (a few ms of grouping); one inside COALESCE_MS of a reload waits for it.
        val dirty = kotlinx.coroutines.channels.Channel<Unit>(kotlinx.coroutines.channels.Channel.CONFLATED)
        if (MessagePage.enabled) launch {
            for (u in dirty) {
                // The two events one incoming message emits arrive a few ms apart: wait a beat so they are ONE read (measured: 2 reads per message
                // before, the second 0.2 s after the first), then take whatever marked the thread dirty meanwhile.
                kotlinx.coroutines.delay(MessagePage.LEAD_MS); dirty.tryReceive()
                refreshChanSaved(); refreshServerSaved(); reload(); infoVersion++
                kotlinx.coroutines.delay(MessagePage.COALESCE_MS)
            }
        }
        Core.events.collect { e ->
            if (e is EngineEventFfi.MessagesChanged && conversation.id in e.conversationIds) {
                if (MessagePage.trace) chat.cipherline.nativeapp.core.ClLog.d("CLMSGPAGE", "event MessagesChanged")
                if (MessagePage.enabled) dirty.trySend(Unit) else { refreshChanSaved(); refreshServerSaved(); reload(); infoVersion++ }
            }
            if (e is EngineEventFfi.OwnDataChanged && e.slot == "personal_saves") refreshChanSaved()
            if (serverId != null && e is EngineEventFfi.ChannelKeysChanged && conversation.id in e.channelIds) {
                launch { runCatching { Core.engine.syncChannel(serverId, conversation.id, null) } }
            }
        }
    }

    // Older pages when the top of history comes into view.
    // derivedStateOf (speed-pass): rebuilt only when the messages / saved set / gaps really change. It was `remember(messages.toList(), …)`, which
    // copied the list and deep-compared every message on EVERY recomposition of the thread (typing, presence, read state, scroll...).
    // scroll-perf: `rowReuse` keeps an unchanged row the SAME FeedItem instance across rebuilds, so Compose skips it (see RowReuse); the build itself no longer parses a timestamp per message.
    val rowReuse = remember(conversation.id) { RowReuse() }
    val feed by remember(chanSaved, gaps) { androidx.compose.runtime.derivedStateOf {
        ScrollPerf.timed("feed") {
            val shown = if (chanSaved.isEmpty()) messages.toList() else messages.map { m ->
                if (m.id in chanSaved) m.copy(saved = true, saveGlyph = !m.pinned) else m
            }
            buildFeed(shown, zone, today, context, gaps, rowReuse).asReversed()
        }
    } }
    LaunchedEffect(listState, feed.size) {
        androidx.compose.runtime.snapshotFlow { listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index }.collect { last ->
            if (!reachedStart && grown && last != null && last >= feed.size - 8 && messages.isNotEmpty()) {
                var older = withContext(Dispatchers.IO) { messagePage.read(conversation.id, messages.first().orderAt, PAGE.toUInt(), emptyList()) }
                if (older.isEmpty() && serverId != null) {
                    // A server channel keeps only a page or two on the phone: the rest is on the
                    // server (50 a time, verified + decrypted by the core). 0 rows = the top.
                    val got = runCatching { Core.engine.syncChannelOlder(serverId, conversation.id) }.getOrNull()
                    older = withContext(Dispatchers.IO) { messagePage.read(conversation.id, messages.first().orderAt, PAGE.toUInt(), emptyList()) }
                    if (got == null) return@collect // offline: try again when it scrolls
                    if (got == 0u) reachedStart = true
                } else if (older.size < PAGE && serverId == null) reachedStart = true
                ScrollTrace.prog("older-page+${older.size}", listState)
                // scroll-perf tracer (CLSCROLLPERF): how long the main thread takes to show the page that just landed (two frames after the merge).
                if (ScrollPerf.on) scope.launch { val t0 = System.nanoTime(); androidx.compose.runtime.withFrameNanos { }; androidx.compose.runtime.withFrameNanos { }; ScrollPerf.record("older.2frames", (System.nanoTime() - t0) / 1000) }   // (the screen's scope: this effect restarts when the feed grows, which would cancel a child launched here)
                messages.addAll(0, older)
            }
        }
    }

    // scroll-perf: the core calls a text row makes on its first composition are done for the rows around the viewport, on a background thread, before
    // they scroll in (RowWarm / RowFacts). Nearest rows first, in the direction of travel.
    // While a scroll is in progress it POLLS (every 100 ms; a pass only when the position moved 16 rows or the row count changed) instead of reacting to
    // every frame: a flow emission per frame cancelled the previous pass each time, and the cancellation (stack-trace recovery included) cost more
    // main-thread time per frame than the rows it prepared saved (measured: +1.4 ms per frame during a fling). At rest it does nothing: no timer, no wake-up.
    // (Pictures are NOT decoded ahead: tried, measured, and it made the fling back toward the newest ~10x costlier on the UI thread and saved nothing; see docs/handoff/scroll-perf.md.)
    run {
        val warmContext = context.applicationContext
        LaunchedEffect(listState, conversation.id) {
            var lastKey = -1L; var lastFirst = 0
            suspend fun pass() {
                if (RowWarm.off) return
                val first = listState.firstVisibleItemIndex
                val items = feed
                val key = (first / 16).toLong() * 1_000_003L + items.size
                if (key == lastKey) return
                val dir = if (first >= lastFirst) 1 else -1
                lastFirst = first; lastKey = key
                val me = Core.me
                val roles = channelColors.role
                withContext(Dispatchers.Default) {
                    // (a low-end phone warms half as far: fewer cores to spare)
                    val reach = if (chat.cipherline.nativeapp.core.DeviceClass.lowEnd) 28 else 56
                    val back = if (chat.cipherline.nativeapp.core.DeviceClass.lowEnd) 4 else 8
                    val ahead = (if (dir > 0) first until minOf(items.size, first + reach) else (first downTo maxOf(0, first - reach)))
                    val behind = (if (dir > 0) (first - 1 downTo maxOf(0, first - back)) else (first + 1 until minOf(items.size, first + back + 1)))
                    for (i in ahead + behind) {
                        val m = (items.getOrNull(i) as? FeedItem.Row)?.m ?: continue
                        RowWarm.warmRow(m, me, serverId, warmContext, roles)
                    }
                }
            }
            // An emission when a scroll starts or stops or the row count changes (rare); the poll runs only inside a scroll.
            androidx.compose.runtime.snapshotFlow { listState.isScrollInProgress to feed.size }.collectLatest { (scrolling, _) ->
                pass()
                while (scrolling && listState.isScrollInProgress) { delay(100); pass() }
            }
        }
    }

    var cooldownKick by remember { mutableStateOf(0) }
    // Slowmode (desktop-gaps): the channel's clock; the server enforces it (429 SLOWMODE_ACTIVE), this holds Send back and counts down.
    val moderation = rememberChannelModeration(if (serverId != null) conversation.id else null)
    var slowKick by remember { mutableStateOf(0) }
    val slowLeft = rememberSlowmodeLeft(if (serverId != null) conversation.id else null, moderation?.effectiveSeconds ?: 0u, slowKick to notice)
    fun send(everyoneConfirmed: Boolean = false, previewsStaged: Boolean = false) {
        if (!mayPost(gatesKnown, frozenKnown, gates.canSend, frozen)) return
        // `@Name` picked from the list → the wire token desktop sends (`<@u:id:Name>`).
        val composed = uniffi.cl_ffi.encodeMentionables(draft.trimEnd(), mentionPicks.toList())
        // What desktop's composer sends for the same formatting (format::wire), and the uniform size as the message field.
        val outgoing = if (mode is Mode.Edit) null else uniffi.cl_ffi.formatOutgoing(composed)
        val text = outgoing?.text ?: composed
        val sendFont = fmtPanel.font
        val sendSize = outgoing?.size
        // The card style for THIS message (only where styling is allowed; the core re-checks and normalises).
        val sendCard = fmtPanel.card.style?.takeIf { canStyle }
        // Link previews: the core waits (at most 1.5 s) for previews still building, attaches the pictures and stages the list; then this same send runs.
        if (!previewsStaged && LinkPreviewState.available && text.contains("http", ignoreCase = true)) {
            if (linkPreviews.finalizing) return
            linkPreviews.finalizing = true
            scope.launch {
                runCatching { linkPreviews.finalize(text, (mode as? Mode.Edit)?.m?.id) }
                linkPreviews.finalizing = false
                send(everyoneConfirmed, previewsStaged = true)
            }
            return
        }
        when (val m = mode) {
            is Mode.Edit -> {
                if (text.isBlank()) return // desktop: an empty edit does nothing
                // Desktop's composer bytes for the same formatting; a uniform size travels as the `size` field.
                val out = uniffi.cl_ffi.formatOutgoing(text)
                // The card style rides only when changed during the edit (desktop cardStyleEditField).
                runCatching { Core.engine.editMessageCarded(m.m.id, out.text, fmtPanel.font, out.size, fmtPanel.card.touched, fmtPanel.card.style) }.onFailure { notice = errText(it); return }
                fmtPanel.font = null
                fmtPanel.card.clear()
                mentionPicks.clear()
                draft = m.draftBefore
            }
            else -> {
                if (text.isBlank() && staged.isEmpty()) return
                // CHAT-087/088: a refused send (5 in 5 s) starts the visible "you can send again in Ns" countdown instead of doing nothing.
                if (Core.engine.sendCooldownSecs() > 0u) { cooldownKick++; return }
                // Slowmode: not yet (an edit is not a new message and goes through). The draft stays editable.
                if (serverId != null && slowLeft > 0) { slowKick++; return }
                if (!gates.canEmbed && uniffi.cl_ffi.textHasUrl(text)) { notice = uniffi.cl_ffi.noEmbedStrip()[0] + ": remove the URL to send."; return }
                // Big room @everyone / @here: ask first; the draft stays exactly as typed.
                if (!everyoneConfirmed && text.isNotBlank()) Core.engine.everyoneAsk(conversation.id, text)?.let { everyoneAsk = it; return }
                stickPending = true
                val files = staged.toList()
                chat.cipherline.nativeapp.share.ShareShortcuts.reported(context)   // share-redo: Direct Share follows what you message
                val replyTo = (m as? Mode.Reply)?.m?.id
                if (files.isEmpty()) {
                    // A refused send (no permission, slow down, not signed in) keeps the draft and says why.
                    runCatching { Core.engine.sendTextCarded(conversation.id, text, replyTo, sendFont, sendSize, sendCard) }.onFailure { notice = errText(it); return }.onSuccess { id -> val late = linkPreviews.takeLate(); if (late.isNotEmpty()) PageSnapshotWorker.background { linkPreviews.attachLate(id, text, late) } }
                } else if (serverId != null && Explicit.sendBlocks(serverId, conversation.id) && files.any { uniffi.cl_ffi.explicitIsCheckableMime(it.mime) }) {
                    // Explicit images, a server whose rule is Block (desktop gateBlockedUploads): the sender's device checks the staged pictures
                    // FIRST; a picture it labels explicit is refused, the draft and the other files stay exactly as they were.
                    stickPending = false
                    scope.launch {
                        val prepared = files.map { f -> f to runCatching { withContext(Dispatchers.IO) { copyForUpload(context, f) } }.getOrNull() }
                        val ready = prepared.mapNotNull { (f, l) -> l?.let { f to it } }
                        val refused = runCatching { Core.engine.explicitBlockedStaged(conversation.id, ready.map { it.second.file.absolutePath }, ready.map { it.first.name }, ready.map { it.second.mime }) }.getOrDefault(emptyList())
                        if (refused.isNotEmpty()) {
                            ready.forEach { runCatching { it.second.file.delete() } }
                            staged.removeAll { it.name in refused }
                            notice = "${Explicit.copy.notSentTitle}: ${uniffi.cl_ffi.explicitBlockedMessage(refused)}"
                            return@launch
                        }
                        // Nothing refused: send exactly as below (the copies are already made).
                        staged.clear()
                        draft = ""
                        mentionPicks.clear()
                        for ((f, local) in prepared) {
                            if (local == null) { notice = "Couldn’t attach ${f.name}."; continue }
                            runCatching { Core.engine.queueAttachment(conversation.id, local.file.absolutePath, local.name, local.mime) }.onFailure { notice = "Couldn’t attach ${f.name}." }
                        }
                        if (text.isNotBlank()) runCatching { Core.engine.sendTextCarded(conversation.id, text, replyTo, sendFont, sendSize, sendCard) }.onFailure { notice = errText(it); draft = composed }
                    }
                    return
                } else {
                    staged.clear()
                    scope.launch {
                        // Desktop order: one message per file, then the text as its own message.
                        for (f in files) {
                            runCatching {
                                val local = withContext(Dispatchers.IO) { copyForUpload(context, f) }
                                Core.engine.queueAttachment(conversation.id, local.file.absolutePath, local.name, local.mime)
                            }.onFailure { notice = (it as? UploadPrep.Refused)?.message ?: "Couldn’t attach ${f.name}." }
                        }
                        if (text.isNotBlank()) runCatching { Core.engine.sendTextCarded(conversation.id, text, replyTo, sendFont, sendSize, sendCard) }.onFailure { notice = errText(it); draft = composed }.onSuccess { id -> val late = linkPreviews.takeLate(); if (late.isNotEmpty()) PageSnapshotWorker.background { linkPreviews.attachLate(id, text, late) } }
                    }
                }
                // Moments (desktop ChatPane): structural facts only, never the text. Your first message to your own notes chat;
                // an @mention of yourself; @everyone / @here in a server where nobody else is.
                if (conversation.isSelf) Moments.request("note-to-self")
                if (text.isNotBlank()) {
                    val me = Core.me
                    // @everyone / @here travel as plain text (only user / role picks are kept), so read the token off the wire text.
                    val everyone = Regex("(^|\\s)@(everyone|here)\\b").containsMatchIn(text)
                    if (serverId != null && everyone && mentionable.none { it.kind == "user" && it.id != me }) Moments.request("echo-everyone", serverId, serverName)
                    else if (mentionPicks.any { it.kind == "user" && it.id == me } || (me != null && text.contains("<@u:$me:"))) Moments.request("self-ping")
                }
                mentionPicks.clear()
                draft = ""
                if (serverId != null) slowKick++   // the send opened the slowmode window
                ReviewPrompt.afterMessage()   // rate-the-app: a good moment is the 20th message overall (the core counts and decides; ui/ReviewPrompt.kt)
                // Desktop: font, size and card style are per message (reset after a send).
                fmtPanel.font = null
                fmtPanel.card.clear()
            }
        }
        mode = Mode.None
        linkPreviews.reset()
    }

    var selfReacts by remember { mutableStateOf<List<Long>>(emptyList()) }
    fun react(id: String, emoji: String, on: Boolean) {
        runCatching { Core.engine.react(id, emoji, on) }.onFailure { notice = errText(it) }.onSuccess {
            // Egg (desktop selfReact): ten reactions to your OWN messages inside two minutes.
            if (on && messages.firstOrNull { it.id == id }?.authorUserId == Core.me) {
                val r = uniffi.cl_ffi.eggSelfReact(selfReacts, System.currentTimeMillis()); selfReacts = r.times
                if (r.fire) Moments.request("self-fan")
            }
        }
    }

    fun startEdit(m: MessageFfi) {
        mode = Mode.Edit(m, if (mode is Mode.Edit) (mode as Mode.Edit).draftBefore else draft)
        // The message's font goes into the picker and its `size` field becomes spans over its text (desktop applyMessageSize).
        val st = runCatching { uniffi.cl_ffi.messageStyle(m.contentJson) }.getOrNull()
        fmtPanel.font = st?.font
        // The edit shows (and keeps, unless changed) the message's own card style (desktop startEdit).
        fmtPanel.card.startEdit(m.cardStyle, conversation.id)
        draft = uniffi.cl_ffi.formatApplyMessageSize(m.bodyText ?: "", st?.size)
        // Keep the message's mentions when it is saved again.
        mentionPicks.clear()
        for (seg in uniffi.cl_ffi.textSegments(m.bodyRaw ?: "", null)) {
            if (seg is uniffi.cl_ffi.TextSegmentFfi.UserMention && seg.userId != null) mentionPicks.add(uniffi.cl_ffi.MentionableFfi("user", seg.userId!!, seg.label, null))
            if (seg is uniffi.cl_ffi.TextSegmentFfi.RoleMention) mentionPicks.add(uniffi.cl_ffi.MentionableFfi("role", seg.roleId, seg.label, null))
        }
        // UT-N: Edit filled the composer but the keyboard stayed down (the action sheet was still
        // closing and kept the window focus). Ask again once it has gone, and show the keyboard.
        scope.launch {
            runCatching { composerFocus.requestFocus() }
            kotlinx.coroutines.delay(350)
            runCatching { composerFocus.requestFocus() }
            keyboardController?.show()
        }
    }

    /** Scroll to a message by its local row id (loading older history if it is not on screen) and flash it. */
    suspend fun jumpToId(id: String): Boolean {
        var idx = feed.indexOfFirst { it is FeedItem.Row && it.m.id == id }
        if (idx < 0) {
            // Older than what is loaded (a pin, a search hit, a quoted reply): load back to it first.
            val depth = withContext(Dispatchers.IO) { Core.engine.messageDepth(conversation.id, id) } ?: return false
            val heldNow = messages.toList()
            val older = withContext(Dispatchers.IO) { messagePage.read(conversation.id, null, depth + 10u, heldNow) }
            messages.clear(); messages.addAll(older)
            kotlinx.coroutines.delay(50)
            idx = buildFeed(messages, zone, today, context).asReversed().indexOfFirst { it is FeedItem.Row && it.m.id == id }
            if (idx < 0) return false
        }
        // Reverse layout: offset 0 parks the target on the bottom edge (under the "Jump to latest" pill); lift it into the upper-middle.
        val lift = -(listState.layoutInfo.viewportSize.height / 3)
        if (reduce) listState.scrollToItem(idx, lift) else listState.animateScrollToItem(idx, lift)
        highlight = id
        kotlinx.coroutines.delay(1800)
        if (highlight == id) highlight = null
        return true
    }

    // A tapped notification lands on the message it announced (first unread of a stack): scroll + highlight, loading
    // older history when needed. Waits for the feed to exist; consumed once.
    LaunchedEffect(conversation.id) {
        chat.cipherline.nativeapp.core.Push.jumpRequest.collect { req ->
            if (req == null || req.first != conversation.id) return@collect
            chat.cipherline.nativeapp.core.Push.jumpRequest.value = null
            var waited = 0
            while (feed.isEmpty() && waited < 40) { kotlinx.coroutines.delay(50); waited++ }
            kotlinx.coroutines.delay(250)
            jumpToId(req.second)
        }
    }

    fun jumpTo(id: String) {
        scope.launch { if (!jumpToId(id)) notice = "That message is no longer on this phone." }
    }

    // Tap on the quote above a reply (desktop: jumpToMessage). The reply's reference can be an alias of
    // the original's row id (a channel server id, a client_msg_id), so the core resolves it
    // (`replyToTargetId`). Not on the phone: a server channel pages older history in from the relay until
    // the original turns up; a DM keeps nothing server-side, so it is simply gone. Never silent.
    fun jumpToReply(m: MessageFfi) {
        val ref = m.replyToId ?: return
        scope.launch {
            if (m.replyToState == "deleted") { notice = "That message was deleted."; return@launch }
            var target = m.replyToTargetId
            if (target == null && serverId != null) {
                var pages = 0
                while (target == null && pages < 40) {
                    val got = withContext(Dispatchers.IO) { runCatching { Core.engine.syncChannelOlder(serverId, conversation.id) }.getOrNull() } ?: break
                    pages++
                    target = withContext(Dispatchers.IO) { Core.engine.replyTargetId(conversation.id, ref) }
                    if (got == 0u) break
                }
            }
            if (target == null) {
                notice = if (serverId != null) "That message is no longer available in this channel." else "The original message is no longer on this phone."
                return@launch
            }
            if (!jumpToId(target)) notice = "Couldn’t find that message."
        }
    }

    val keyboardOpen = WindowInsets.isImeVisible
    // Usability U6: a sheet (message actions, emoji picker) opened while the keyboard is up is laid
    // out above the keyboard and then chases it down — it jumps and shows a black band for a few
    // frames. Close the keyboard first and open the sheet once it is down (at most ~350 ms later,
    // so a keyboard that never reports "hidden" cannot swallow the action). The long-press haptic
    // fires at once, so the press is acknowledged immediately.
    var whenKeyboardDown by remember { mutableStateOf<(() -> Unit)?>(null) }
    var refocusAfterPicker by remember { mutableStateOf(false) }
    fun openWhenKeyboardDown(open: () -> Unit) {
        if (!keyboardOpen) { open(); return }
        whenKeyboardDown = open
        focus.clearFocus()
    }
    whenKeyboardDown?.let { pending ->
        LaunchedEffect(pending, keyboardOpen) {
            if (keyboardOpen) kotlinx.coroutines.delay(350)
            if (whenKeyboardDown === pending) { whenKeyboardDown = null; pending() }
        }
    }
    val title = conversationTitle(conversation)
    val conn by Core.connection.collectAsStateCompat()

    // smooth-android: the channel's topic without a main-thread core read. It was `serverLayout()` (the whole server's layout) in the FIRST
    // composition of a channel, i.e. inside the frame the channel slides in, and again on every composition of the channel info page.
    // First value: the server pane's cached layout (memory, the pane the channel was opened from); then one worker read per version.
    var topic by remember(serverId, conversation.id) { mutableStateOf(serverId?.let { sid -> ServerPaneCache.layouts[sid]?.channels?.firstOrNull { it.channelId == conversation.id }?.topic }) }
    LaunchedEffect(serverId, conversation.id, topicVersion, infoVersion) {
        val sid = serverId ?: return@LaunchedEffect
        val layout = withContext(Dispatchers.IO) { runCatching { Core.engine.serverLayout(sid) }.getOrNull() } ?: return@LaunchedEffect
        topic = layout.channels.firstOrNull { it.channelId == conversation.id }?.topic
    }

    Column(Modifier.fillMaxSize().abyssSnow().imePadding()) {
        // CHAT-123 (desktop ChatPane:6603-6640): a DM header names what the friend is playing, and the name opens their profile.
        val dmPeer = conversation.otherUserId?.takeIf { conversation.kind == "dm" && !conversation.isSelf }
        // dm-status (owner 2026-11-20, "I can't see your status in the DM a notification took me to"): the header shows the
        // peer's avatar with the SAME presence badge as the DM list row (HomeScreen ConversationRow: status, phone glyph,
        // controller), read from the same source (friends() + live presence) and refreshed on every FriendsChanged — which
        // the core emits for user:status_changed and presence snapshots. Collector first, then the first read, so an event
        // that lands while the first read runs (cold start from a notification) is not lost.
        var peer by remember(dmPeer) { mutableStateOf<uniffi.cl_ffi.PersonFfi?>(null) }
        val peerGame = peer?.takeIf { !it.onMobile && it.status != "offline" }?.game
        LaunchedEffect(dmPeer) {
            if (dmPeer == null) return@LaunchedEffect
            suspend fun read() { peer = withContext(Dispatchers.IO) { Core.engine.friends()?.accepted?.firstOrNull { it.userId == dmPeer } } }
            launch { Core.events.collect { e -> if (e is EngineEventFfi.FriendsChanged) read() } }
            read()
        }
        val headerAvatar: (@Composable () -> Unit)? = if (serverId == null && (conversation.kind == "dm" || conversation.kind == "group")) ({
            val avatarId = conversation.otherUserId ?: conversation.id
            if (dmPeer != null) {
                val p = peer
                val status = p?.status ?: "offline"
                val label = headerPresenceLabel(status, p?.onMobile == true)
                // Owner 2026-11-24: no rings in the DM title bar (ClPresenceStyle.NoRings, the default outside profile previews).
                ClAvatar(avatarId, title, Cl.Geometry.TopBar.avatar.dp, Modifier.semantics { contentDescription = label },
                    status = chat.cipherline.nativeapp.design.clPresenceOf(status), surface = Cl.Colors.abyss,
                    onMobile = p?.onMobile == true, playing = p?.game != null && status != "offline")
            } else ClAvatar(avatarId, title.removeSuffix(" (You)"), Cl.Geometry.TopBar.avatar.dp, surface = Cl.Colors.abyss)
        }) else null
        // Desktop's DM/group header subtitle: "Playing X" for a DM, "Group Chat" for a group (ChatPane DM / Group header).
        val headerSub = connectionLabel(conn) ?: (serverName ?: peerGame?.let { "Playing $it" } ?: if (serverId == null && conversation.kind == "group") "Group Chat" else null)
        ClTopBar(if (conversation.kind == "channel") "# $title" else title, headerSub, onBack = onBack, titleLeading = headerAvatar, onTitleClick = if (conversation.kind == "dm" || conversation.kind == "group") ({ info = true })
                // ui-3 #11: a channel's title shows its topic (the topic no longer sits in the chat); no topic = the channel panel.
                else if (serverId != null) ({ if (!topic.isNullOrBlank()) topicOpen = true else channelInfo = true }) else null,
            // Owner 2026-11-20: no lock button in the header; a small chevron after a DM/group name says "this opens the panel on the right".
            titleTrailing = if (conversation.kind == "dm" || conversation.kind == "group") ({ TitleChevron(if (conversation.kind == "dm") "opens profile" else "opens details") })
                else if (serverId != null && moderation != null && (moderation.ageRestricted || moderation.slowmodeSeconds > 0u)) ({ ModerationChips(moderation) }) else null,
            right = if (serverId != null) {
            { ClButton(null, { channelInfo = true }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, icon = ClIcons.Users, iconOnly = true, contentDescription = "Members") } // owner 2026-11-17: a members icon, not (i); opens channel info + its member list
        } else if (conversation.kind == "group" || conversation.kind == "dm") {
            // Desktop's right panel (chat info).
            {
                // usertest3: on a narrow phone or a large font four header buttons left the chat's NAME as
                // "…". Then the header keeps voice + info: video starts from the call's camera button and
                // the safety shield lives in chat info (and the trust strip).
                val narrowHeader = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp / androidx.compose.ui.platform.LocalDensity.current.fontScale < 330f
                // Desktop's header call buttons: voice, then video. Joins the live call if there is one.
                if (!frozen && !conversation.isSelf) {
                    ClButton(null, { chat.cipherline.nativeapp.calls.CallPermission.then(false) { chat.cipherline.nativeapp.calls.CallManager.start(conversation.id, title, video = false) } }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, icon = ClIcons.PhoneCall, iconOnly = true, contentDescription = "Start Voice Call")
                    if (!narrowHeader) ClButton(null, { if (Billing.statusJson != null && !Core.engine.isPaid()) Billing.promptUpgrade("video_call") else chat.cipherline.nativeapp.calls.CallPermission.then(true) { chat.cipherline.nativeapp.calls.CallManager.start(conversation.id, title, video = true) } }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost, size = chat.cipherline.nativeapp.design.ClButtonSize.Sm, icon = ClIcons.Video, iconOnly = true, contentDescription = "Start Video Call")
                }
                // dm-status: the header avatar takes ~42 dp; below 400 dp (a 360 dp phone) the shield goes too so a DM name keeps
                // ~13 characters instead of 7. The safety number stays in chat info ("Verify safety number") and the trust strip.
                val roomyHeader = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp / androidx.compose.ui.platform.LocalDensity.current.fontScale >= 400f
                if (!conversation.isSelf && !narrowHeader && roomyHeader) TrustShield(conversation, title)
            }
        } else null)
        TrustStrip(conversation, title)
        // ui-3 #11 (owner 2026-11-17): the topic is NOT in the chat any more — it lives in the channel panel
        // (members icon / swipe left) and the title shows it.
        // Owner rule O2: swipe right-to-left anywhere in the chat to open its info page — the page
        // follows the finger in from the right and commits or springs back (design/PageStack.kt).
        val infoKind = conversation.kind == "dm" || conversation.kind == "group"
        Box(Modifier.weight(1f).onGloballyPositioned { feedBottomY = it.positionInWindow().y + it.size.height }
            // The composer growing (reply strip, keyboard) shrinks the feed from below: a reverse list pins its
            // bottom edge, so everything the user is reading would jump up. Scroll by the lost height to keep it put
            // (only when reading history: at the bottom the newest message should stay on the composer).
            .onSizeChanged { sz ->
                val d = lastFeedHeight - sz.height
                if (lastFeedHeight > 0 && d != 0 && !atBottom && !listState.isScrollInProgress && !fingerDown.value) resizeDeltas.trySend(d.toFloat()) // applied after layout (scrolling inside a layout callback crashes Compose)
                lastFeedHeight = sz.height
            }
            .swipeToOpen(if (infoKind) infoOpener else channelInfoOpener, enabled = infoKind || serverId != null)) {
            // UT-N: a brand-new DM or group was a blank black page ("did it work?"). Desktop's empty
            // conversation copy (ChatPane emptyChatCopy), phone-worded; drawn under the empty list.
            // CHAT-034: an empty server channel says so (desktop `emptyChatCopy`), once its first fetch has settled and no key wait is up.
            // channel-blank: the first fetch of a channel with nothing on the phone yet shows desktop's spinner (ChatPane), never a blank
            // page; a device with no key for it gets the key-wait layer instead (the core holds the list for it, key_wait_pane.rs).
            val fill = feedFill(messages.isEmpty() && firstReadDone, serverId != null, keyWaitLoading, keyWait?.holdList == true)
            if (fill == FeedFill.Spinner) Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                androidx.compose.material3.CircularProgressIndicator(Modifier.size(22.dp).semantics { contentDescription = "Loading messages" }, color = Cl.Colors.lume, strokeWidth = 2.dp)
            }
            if (fill == FeedFill.Empty) Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                chat.cipherline.nativeapp.design.ClEmptyState(
                    if (serverId != null) "#${title.removePrefix("#")} is empty" else "No messages yet",
                    if (serverId != null) "First message sets the tone. It’s encrypted either way."
                    else if (conversation.kind == "group") "Everyone here has their own keys. Nothing leaves this phone readable."
                    else "Whatever you send $title is encrypted on this phone before it leaves.",
                )
            }
            // remember: a NEW ViewConfiguration per recomposition makes Compose reset every pointer-input
            // node under it (PointerInputModifierNode.onViewConfigurationChange), which cancels a drag that is
            // in flight — any recomposition mid-scroll (atBottom flipping, a read receipt, a message) killed the
            // user's scroll after a split second. This was the "scrolls, stops, rescroll" bug.
            val baseViewConfiguration = LocalViewConfiguration.current
            val rememberedViewConfiguration = remember(baseViewConfiguration) { threadViewConfiguration(baseViewConfiguration) }
            val viewConfiguration = if (ScrollTrace.legacy()) threadViewConfiguration(baseViewConfiguration) else rememberedViewConfiguration // legacy = regression-test negative control
            CompositionLocalProvider(LocalViewConfiguration provides viewConfiguration, LocalChannelColors provides channelColors, LocalFeedScrolling provides feedScrolling) {
                LazyColumn(
                    state = listState,
                    reverseLayout = true,
                    modifier = Modifier.fillMaxSize().then(if (keyWait?.holdList == true) Modifier.alpha(0f) else Modifier).trackFeedTouch(fingerDown).then(
                        // Keyboard open: a tap on the feed only dismisses it (consumed, no save / edit).
                        if (keyboardOpen) Modifier.pointerInput(Unit) { detectTapGestures { focus.clearFocus() } } else Modifier,
                    ).then(
                        // The "^" panel open: a tap on the feed closes it (like a tap outside any popup).
                        if (fmtPanel.open) Modifier.pointerInput(Unit) { detectTapGestures { fmtPanel.close() } } else Modifier,
                    ),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(top = 8.dp, bottom = 8.dp),
                ) {
                    // contentType: lets the lazy list reuse a composed row for a row of the same shape (a text row for a text row) instead of
                    // rebuilding its node tree when scrolling (speed-pass).
                    items(feed, key = { it.key }, contentType = { when (it) { is FeedItem.Divider -> "divider"; is FeedItem.Gap -> "gap"; is FeedItem.Row -> it.m.kind } }) { item ->
                        // A deleted row fades out. No placement animation: rows resize as embeds and
                        // images decrypt, and gliding those made neighbours overlap mid-flight.
                        Box(if (reduce) Modifier else Modifier.animateItem(
                            fadeInSpec = null,
                            placementSpec = null,
                            fadeOutSpec = androidx.compose.animation.core.tween(Cl.Timings.modalExit.toInt()),
                        )) {
                        when (item) {
                            is FeedItem.Divider -> DateDivider(item.label)
                            is FeedItem.Gap -> if (serverId != null) HistoryGapRow(serverId, conversation.id, item.gap)
                            is FeedItem.Row -> MessageRow(
                                item, zone, today,
                                highlighted = highlight == item.m.id,
                                arriving = item.m.id in arriving,
                                interactive = !keyboardOpen,
                                onTap = {
                                    if (canToggleSave(item.m)) {
                                        haptics.performHapticFeedback(HapticFeedbackType.ToggleOn)
                                        toggleSave(item.m)
                                    }
                                },
                                onDoubleTap = { if (canEdit(item.m)) { haptics.performHapticFeedback(HapticFeedbackType.LongPress); startEdit(item.m) } },
                                onLongPress = { haptics.performHapticFeedback(HapticFeedbackType.LongPress); val m = item.m; openWhenKeyboardDown { sheetFor = m } },
                                onKeyboardTap = { focus.clearFocus() },
                                onReaction = { emoji, mine -> if (gatesKnown && frozenKnown && !frozen) react(item.m.id, emoji, !mine) },
                                onQuote = { jumpToReply(item.m) },
                                onRetry = { runCatching { Core.engine.retryMessage(item.m.id) } },
                                onDiscard = { runCatching { Core.engine.discardMessage(item.m.id) } },
                                onReply = { if (gates.canSend && !frozen) { mode = Mode.Reply(item.m); scope.launch { composerFocus.requestFocus() } } },
                                onSaveFile = { startSave(item.m) },
                                onOpenImage = { bmp -> lightbox = item.m to bmp },
                                serverId = serverId,
                                archived = item.m.id in serverSaved,
                            )
                        }
                        }
                    }
                    if (reachedStart && serverId != null && messages.isNotEmpty()) item(key = "start-note") { StartOfChatNote(conversation.title) }
                }
            }
            // SRV-089: the staged "getting this channel's keys" layer replaces the feed while it waits; one banner once it gives up.
            if (serverId != null && keyWait != null) {
                if (keyWait.phase == "shown" || keyWait.phase == "exiting") ChannelKeyWaitLayer(keyWait, Modifier.matchParentSize())
                // channel-blank: "pending" holds the list back (<= 1.2 s) while a refresh decides whether the layer is needed; it drew nothing.
                if (keyWait.phase == "pending") Box(Modifier.matchParentSize(), contentAlignment = Alignment.Center) {
                    androidx.compose.material3.CircularProgressIndicator(Modifier.size(22.dp).semantics { contentDescription = "Loading messages" }, color = Cl.Colors.lume, strokeWidth = 2.dp)
                }
                // The banner can be swiped away. Dismissed = hidden for THIS wait: it comes back only after the banner has gone (keys
                // arrived, the wait ended) and a new wait episode raises it again. The pane and the composer's own state are untouched.
                var bannerDismissed by remember(conversation.id) { mutableStateOf(false) }
                LaunchedEffect(keyWait.banner) { if (!keyWait.banner) bannerDismissed = false }
                if (keyWait.banner && keyWait.phase == "hidden" && !bannerDismissed) ChannelKeyWaitBanner(keyWait, serverId, conversation.id, Modifier.align(Alignment.TopCenter), onDismiss = { bannerDismissed = true })
            }
            // Desktop: the pill sits just above the composer (the bottom edge of the feed), never over the first lines.
            chat.cipherline.nativeapp.design.ClPopover(!atBottom, Modifier.align(Alignment.BottomCenter).padding(bottom = 12.dp)) {
                JumpToLatest(Modifier) {
                    userHold = false
                    scope.launch { if (reduce) listState.scrollToItem(0) else listState.animateScrollToItem(0) }
                }
            }
        }
        TypingLine(conversation.id)
        // Desktop: a DM with someone who is no longer your friend keeps its history but cannot be
        // written in — the composer becomes this note.
        if (frozen) Row(
            Modifier.fillMaxWidth().navigationBarsPadding().padding(12.dp)
                .background(Cl.Colors.surface, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.bright.copy(alpha = 0.06f), RoundedCornerShape(12.dp))
                .padding(horizontal = 18.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ClIcon(ClIcons.RemoveFriend, 16.dp, Cl.Colors.faint)
            androidx.compose.material3.Text(androidx.compose.ui.text.buildAnnotatedString {
                append("You are no longer friends with ")
                withStyle(androidx.compose.ui.text.SpanStyle(color = Cl.Colors.muted, fontWeight = FontWeight(600))) { append(conversationTitle(conversation)) }
                append(". Send a friend request to message again.")
            }, style = Cl.Roles.bodySm, color = Cl.Colors.faint)
        } else {
        MentionAutocomplete(conversation.id, draft, caret, mentionable) { pick, text, c ->
            caret.forced = c; draft = text
            if (pick.kind in setOf("user", "role") && mentionPicks.none { it.kind == pick.kind && it.id == pick.id }) mentionPicks.add(pick)
        }
        if (serverId != null) ChannelRefPicker(draft, serverId) { name, id, start ->
            draft = draft.substring(0, start) + "#" + name + " "
            Core.engine.noteChannelPick(conversation.id, name, id)
        }
        EmojiSuggestions(draft, serverId, serverName) { start, id, glyph ->
            // A picked custom emoji resolves to the picked id at send (not by name).
            if (glyph.startsWith(":")) Core.engine.noteEmojiPick(conversation.id, glyph.trim().trim(':'), id)
            draft = draft.substring(0, start) + glyph
        }
        WatchReactionFailures(conversation.id)
        val cooldown = rememberCooldown(notice to cooldownKick)
        SlowmodeStrip(slowLeft)
        ComposerStrips(draft, gates, cooldown)
        val keyWaiting = rememberChannelKeyWaiting(conversation.id, serverId != null)
        val slot = composerSlot(gatesKnown, frozenKnown, gates.canSend, keyWaiting)
        if (slot == ComposerSlot.ReadOnly) ReadOnlyComposer() else if (slot == ComposerSlot.KeyWait) KeyWaitComposer(conversation.id, draft) else
        HeldComposer(slot == ComposerSlot.Held) {
        Composer(
            placeholder = uniffi.cl_ffi.composerPlaceholder(true, staged.isNotEmpty(), conversation.otherUserId != null && conversation.otherUserId == Core.me).let { base ->
                // Desktop: the late-night line only replaces the plain idle "Message…".
                if (base == "Message…" && staged.isEmpty()) lateNightPlaceholder() ?: base else base
            },
            caret = caret, cooldown = cooldown, slowLeftMs = slowLeft,
            sendBlocked = !gates.canEmbed && uniffi.cl_ffi.textHasUrl(draft),
            onTruncated = { fits -> notice = "Paste truncated: only the first ${"%,d".format(fits)} of your paste were kept." },
            // A typed `:name:` becomes the glyph as its closing colon lands (desktop live shortcodes).
            draft = draft, onDraft = { d -> draft = if (d.length > draft.length) Core.engine.emojiConvertTypedFor(serverId, d) ?: d else d }, mode = mode,
            // Typing → emoji: the keyboard goes down first (U6), and comes back when the picker
            // closes, so you keep typing where you were (as before).
            onEmoji = { refocusAfterPicker = keyboardOpen; openWhenKeyboardDown { emojiPicker = true } },
            onEmojiPress = { EmojiPickerWarm.press(serverId) },   // nav-android: touch-down starts the picker's category read (EmojiPickerWarm.kt)
            staged = staged,
            // (while the gates are unread the buttons are laid out as they will be, but the whole composer is held: no jump when they land)
            onAttach = if (canAttach || !gatesKnown) ({ attachMenu = true }) else null,
            panel = fmtPanel, attach = if (canAttach || !gatesKnown) attachActions else null,
            onStyles = if (canStyle || !gatesKnown) ({ cardPickerFor = "" }) else null,
            previews = { LinkPreviewChips(linkPreviews) },
            onPaste = { uris -> scope.launch { staged.addAll(withContext(Dispatchers.IO) { uris.map { stagedFrom(context, it) } }) } },
            onRemoveStaged = { staged.removeAt(it) },
            onCancel = {
                val m = mode
                if (m is Mode.Edit) { draft = m.draftBefore; fmtPanel.font = null; fmtPanel.card.cancelEdit(conversation.id) }
                mode = Mode.None
            },
            onSend = { send() },
            // CHAT-106 (desktop ChatPane:1951): hardware Up in an empty composer edits your last message, or says there is none.
            onArrowUp = { messages.filter { canEdit(it) }.maxByOrNull { it.orderAt }?.let { startEdit(it); true } ?: false },
            focusRequester = composerFocus,
        )
        }
        }
    }

    selecting?.let { m -> SelectTextSheet(m.bodyText ?: "") { selecting = null } }
    cardPickerFor?.let { target ->
        val restyle = target.takeIf { it.isNotEmpty() }?.let { id -> messages.firstOrNull { it.id == id } }
        CardStylePickerSheet(
            conversation.id,
            current = if (restyle != null) restyle.cardStyle else fmtPanel.card.style,
            title = if (restyle == null) "Style this message" else if (restyle.cardStyle != null) "Edit style" else "Add a style",
            // The tiles preview your own words: the draft, or the message being restyled.
            sample = if (restyle != null) restyle.bodyRaw ?: restyle.bodyText else draft,
            onPick = { json ->
                if (restyle != null) {
                    // Restyle: an edit carrying the new card style and the message's own text, font and size.
                    val st = runCatching { uniffi.cl_ffi.messageStyle(restyle.contentJson) }.getOrNull()
                    if (json != restyle.cardStyle) runCatching { Core.engine.editMessageCarded(restyle.id, restyle.bodyRaw ?: "", st?.font, st?.size, true, json) }.onFailure { notice = errText(it) }
                } else fmtPanel.card.set(json, conversation.id)
            },
            onDismiss = { cardPickerFor = null },
        )
    }
    sheetFor?.let { m -> androidx.compose.runtime.key(m.id) {
        // ClSheet: slides away on an action instead of vanishing (design/Sheets.kt).
        chat.cipherline.nativeapp.design.ClSheet(onDismiss = { if (sheetFor?.id == m.id) sheetFor = null }) { closer ->
            Box(Modifier.onGloballyPositioned { sheetTopY = it.positionInWindow().y }) {
            MessageSheet(
                m,
                closer = closer,
                onReact = { e, on -> react(m.id, e, on) },
                canReact = !frozen && gates.canReact,
                canReply = !frozen && gates.canSend,
                canDelete = !frozen && (m.isMine || gates.canManageMessages),
                // An imported message is reported against the person who imported it (the server stamps the report with the import).
                onReport = if (!m.isMine && (m.imported?.importerUserId ?: m.authorUserId) != null && !m.placeholder && m.kind in setOf("text", "attachment", "klipy_gif", "server_invite")) ({ reportFor = m }) else null,
                onAboutImported = m.imported?.takeIf { it.claimedUserId == null }?.let { _ -> { importedSheetFor = m } },
                onMoreReactions = { reactPicker = m },
                onReply = { mode = Mode.Reply(m); scope.launch { composerFocus.requestFocus() } },
                onEdit = { startEdit(m) },
                onCopy = { clipboard.setText(AnnotatedString(m.bodyText ?: "")) },
                onSelectText = { selecting = m },
                onCopyId = { clipboard.setText(AnnotatedString(m.id)) },
                onSave = { toggleSave(m) },
                // Personal pins in DMs and groups; a channel's pins are server state (Manage Messages).
                onPin = if (conversation.kind == "dm" || conversation.kind == "group") ({ runCatching { Core.engine.setPinned(m.id, !m.pinned) }.onSuccess { if (!m.pinned) chat.cipherline.nativeapp.calls.CallSounds.play(chat.cipherline.nativeapp.calls.CallSounds.Cue.Pinned) } })
                    else if (canPinHere) ({ scope.launch { serverAction { Core.engine.pinChannelMessage(conversation.id, m.id, !m.pinned) } } }) else null,
                // "Save to server" (Save Messages): its own action; a pinned message is always saved.
                serverSave = when {
                    serverId == null || !canSaveToServer -> ServerSave.Hidden
                    m.pinned -> ServerSave.Pinned
                    m.id in serverSaved -> ServerSave.Remove
                    else -> ServerSave.Save
                },
                onServerSave = { scope.launch { serverAction { Core.engine.saveChannelMessageToServer(conversation.id, m.id, m.id !in serverSaved) } } },
                onDelete = { confirmDelete = m },
                onRetry = { runCatching { Core.engine.retryMessage(m.id) } },
                onDiscard = { runCatching { Core.engine.discardMessage(m.id) } },
                onDownload = { startSave(m) },
                onCopyImage = { copyImage(m) },
                onRoles = m.authorUserId?.takeIf { serverId != null && MemberCardNav.canManageRoles(serverId) }?.let { uid -> { MemberCardNav.roles(serverId!!, uid) } },
                // Desktop "Add a style" / "Edit style" on your own sent text message (sent as an edit, same text).
                onStyle = if (canEdit(m) && canStyle && !frozen) ({ cardPickerFor = m.id }) else null,
                // Desktop "Show plain" / "Show style": only when the message has a card this reader would otherwise see.
                onShowPlain = if (m.card != null || m.id in ShownPlain.ids) ({ ShownPlain.set(m.id, m.id !in ShownPlain.ids) }) else null,
                onRemoveEmbed = if (canEdit(m) && !frozen) ({ url -> confirmRemoveEmbed = m to url }) else null,
            )
            }
        }
    } }

    lightbox?.let { (m, bmp) ->
        ImageLightbox(bmp, m.id, m.attachment?.filename ?: "image", onClose = { lightbox = null }, onSave = { startSave(m) }, mime = m.attachment?.mime ?: "image/*")
    }

    if (emojiPicker) EmojiPickerSheet(serverId = serverId, onDismiss = {
        emojiPicker = false
        if (refocusAfterPicker) { refocusAfterPicker = false; scope.launch { runCatching { composerFocus.requestFocus() } } }
    }, onGif = { g ->
        runCatching { Core.engine.sendKlipyGif(conversation.id, g) }
    }, allowGifs = canAttach && gates.canSend, onSticker = if (gates.canSend && !frozen) ({ t: uniffi.cl_ffi.StickerTileFfi ->
        // Desktop handleSendSticker: one tap sends; a reply in progress carries it as a reply.
        val replyTo = (mode as? Mode.Reply)?.m?.id
        scope.launch {
            runCatching { withContext(Dispatchers.IO) { Core.engine.sendSticker(conversation.id, t.kind, t.id, t.serverId, t.name, replyTo) } }
                .onSuccess { if (replyTo != null) mode = Mode.None }.onFailure { notice = errText(it) }
        }
    }) else null, onGifFile = { bytes, name, mime ->
        // A saved GIF file goes out as an attachment (desktop GifPicker handleSelectSaved).
        stickPending = true
        scope.launch {
            runCatching {
                val local = withContext(Dispatchers.IO) {
                    java.io.File(java.io.File(context.filesDir, "media/outgoing").apply { mkdirs() }, java.util.UUID.randomUUID().toString()).apply { writeBytes(bytes) }
                }
                Core.engine.queueAttachment(conversation.id, local.absolutePath, name, mime)
            }.onFailure { notice = "Couldn’t attach $name." }
        }
    }) { _, glyph ->
        // At the caret, not the end (desktop inserts where you are typing).
        PersonalEmojis.parseToken(glyph)?.let { (n, id) -> Core.engine.noteEmojiPick(conversation.id, n, id) }
        val g = composerInsert(glyph); val p = caret.pos.coerceIn(0, draft.length)
        caret.forced = p + g.length; draft = draft.take(p) + g + draft.drop(p)
    }
    reactPicker?.let { m -> EmojiPickerSheet(serverId = serverId, onDismiss = { reactPicker = null }) { _, glyph ->
        val mine = m.reactions.any { it.emoji == glyph && it.mine }
        react(m.id, glyph, !mine)
    } }
    // While the info page only waits pre-composed (design/PageStack.kt warm layer) it must not re-load its storage stats / shared media on every
    // incoming message: it keeps the version it last showed and catches up the moment it is opened.
    // smooth-android: whether the page is open / live is read INSIDE PushPageIf and the page's content. Read here (`opener.active` flips on
    // the first frame of the swipe-to-open, `info` at its release) it recomposed this whole thread screen at both moments of the gesture.
    chat.cipherline.nativeapp.design.PushPageIf({ info }, onBack = { info = false }, opener = infoOpener) {
        ChatInfoScreen(
            liveConversation,
            onBack = { info = false },
            onJump = { id -> info = false; jumpTo(id) },
            onGroupSettings = { groupSettings = true },
            onCloseOrLeave = { leaving = true },
            version = rememberShownVersion(info || infoOpener.active, infoVersion),
        )
    }
    everyoneAsk?.let { ask -> EveryoneConfirmDialog(ask, onConfirm = { everyoneAsk = null; send(everyoneConfirmed = true) }, onCancel = { everyoneAsk = null }) }
    importedSheetFor?.let { m -> m.imported?.let { ImportedAuthorSheet(it, serverId) { importedSheetFor = null } } }
    reportFor?.let { m ->
        val snippet = if (m.klipy != null) "[KLIPY GIF${m.klipy!!.title?.let { ": $it" } ?: ""}]"
            else uniffi.cl_ffi.reportSnippet(m.kind, m.bodyText, m.attachment?.filename, m.sentAt)
        val target = m.imported?.importerUserId ?: m.authorUserId!!
        ReportSheet(target, if (m.imported != null) (runCatching { Core.engine.userName(target) }.getOrNull() ?: "the person who imported this") else m.authorName ?: "this user", snippet, messageId = m.id, onDone = { reportFor = null })
    }
    if (serverId != null) chat.cipherline.nativeapp.design.PushPageIf({ channelInfo }, onBack = { channelInfo = false }, opener = channelInfoOpener) {
        ChannelInfoScreen(conversation, serverId, serverName, topic, onBack = { channelInfo = false }, onJump = { id -> channelInfo = false; jumpTo(id) }, version = rememberShownVersion(channelInfo || channelInfoOpener.active, infoVersion))
    }
    if (topicOpen) Core.engine.serverLayout(serverId ?: "")?.channels?.firstOrNull { it.channelId == conversation.id }?.topic?.let { ChannelTopicDialog(title, it) { topicOpen = false } }
    if (groupSettings) GroupSettingsSheet(liveConversation, onDismiss = { groupSettings = false; infoVersion++ /* UT-N: refresh the member list */ }, onLeave = { groupSettings = false; leaving = true })
    if (leaving) CloseChatDialog(conversation, onDismiss = { leaving = false }, onDone = { leaving = false; onBack() })

    confirmExecutable?.let { m ->
        val name = m.attachment?.filename ?: "file"
        ConfirmDialog(
            title = "Save “$name”?",
            body = "This is a .${name.substringAfterLast('.', "").lowercase()} file: opening it can run a program on your device. Only save it if you trust the sender and were expecting it.",
            confirm = "Save anyway",
            onConfirm = { confirmExecutable = null; startSave(m, confirmed = true) },
            onDismiss = { confirmExecutable = null },
        )
    }

    // The notice toast rises in and fades away (tokens toastIn / toastOut).
    notice?.let { text -> LaunchedEffect(text) { kotlinx.coroutines.delay(2600); if (notice == text) notice = null } }
    var lastNotice by remember { mutableStateOf("") }
    notice?.let { lastNotice = it }
    // CHAT-090: lifted above the keyboard, otherwise "Paste truncated" (raised while typing) sits behind it and is never seen.
    Box(Modifier.fillMaxSize().imePadding().padding(bottom = 96.dp), contentAlignment = Alignment.BottomCenter) {
        androidx.compose.animation.AnimatedVisibility(
            notice != null,
            enter = if (reduce) androidx.compose.animation.fadeIn(androidx.compose.animation.core.tween(Cl.Timings.plainExit.toInt())) else androidx.compose.animation.slideInVertically(androidx.compose.animation.core.tween(Cl.Timings.toastIn.toInt(), easing = chat.cipherline.nativeapp.design.ClEase.decelerate)) { it / 2 } + androidx.compose.animation.fadeIn(androidx.compose.animation.core.tween(Cl.Timings.toastIn.toInt())),
            exit = androidx.compose.animation.fadeOut(androidx.compose.animation.core.tween(Cl.Timings.toastOut.toInt())),
        ) {
            ClText(lastNotice, Cl.Roles.rowSub, ClTone.Body, modifier = Modifier.swipeAwayNotice({ notice = null }, lastNotice).background(Cl.Colors.raise, RoundedCornerShape(12.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(12.dp)).padding(horizontal = 14.dp, vertical = 10.dp))
        }
    }

    confirmRemoveEmbed?.let { (m, url) ->
        ConfirmDialog(
            title = "Remove embed?",
            body = "The preview of this link is removed for everyone. The link stays in your message.",
            confirm = "Remove",
            onConfirm = {
                runCatching { Core.engine.removeEmbed(m.id, url) }.onFailure { notice = errText(it) }
                confirmRemoveEmbed = null
            },
            onDismiss = { confirmRemoveEmbed = null },
        )
    }
    confirmDelete?.let { m ->
        val copy = uniffi.cl_ffi.deleteConfirm(m.isMine)
        ConfirmDialog(
            title = copy.title,
            body = "It will be removed for everyone in this chat.",
            confirm = copy.confirm,
            onConfirm = {
                runCatching { Core.engine.deleteMessage(m.id) }.onFailure { notice = errText(it) }
                if ((mode as? Mode.Edit)?.m?.id == m.id) { draft = (mode as Mode.Edit).draftBefore; mode = Mode.None }
                confirmDelete = null
            },
            onDismiss = { confirmDelete = null },
        )
    }
}

/** The right chevron after a DM / group title (secondary text colour; the whole title is the tap target). */
/** The header avatar's spoken status (TalkBack): the dot is the only place the header shows it. Wording = the DM profile card. */
private fun headerPresenceLabel(status: String, onMobile: Boolean): String {
    val p = chat.cipherline.nativeapp.design.clPresenceOf(status)
    return chat.cipherline.nativeapp.design.clPresenceLabel(p) + if (onMobile && p != chat.cipherline.nativeapp.design.ClPresence.Offline) " · on mobile" else ""
}

@Composable
private fun TitleChevron(description: String) {
    Box(Modifier.size(20.dp).semantics { contentDescription = description }, contentAlignment = Alignment.Center) { ClIcon(ClIcons.ChevronRight, 16.dp, Cl.Colors.muted) }
}

private fun threadViewConfiguration(base: ViewConfiguration) = object : ViewConfiguration by base {
    /** The owner's spec: 250 ms double-tap window, 340 ms long-press. */
    override val doubleTapTimeoutMillis: Long = 250
    override val longPressTimeoutMillis: Long = 340
}

/**
 * Desktop's "looks sent, flags itself if it isn't" (utils/undeliveredSend.ts): a failed send shows
 * the red "!" at once; one still pending 10 s after this phone first showed it does too (UT-N:
 * a message typed in airplane mode looked delivered, with nothing to say it wasn't). The clock is
 * per message id and survives leaving the chat; a late confirmation clears it (status changes).
 */
private const val UNDELIVERED_AFTER_MS = 10_000L
private val pendingSince = java.util.concurrent.ConcurrentHashMap<String, Long>()

@Composable
private fun rememberUndelivered(m: MessageFfi): Boolean {
    if (m.status == "failed") return true
    if (m.status != "pending" || !m.isMine) { pendingSince.remove(m.id); return false }
    val start = pendingSince.getOrPut(m.id) { System.currentTimeMillis() }
    var due by remember(m.id, m.status) { mutableStateOf(System.currentTimeMillis() - start >= UNDELIVERED_AFTER_MS) }
    LaunchedEffect(m.id, m.status) {
        val left = UNDELIVERED_AFTER_MS - (System.currentTimeMillis() - start)
        if (left > 0) kotlinx.coroutines.delay(left)
        due = true
    }
    return due
}

/** The retention countdown (desktop's `· 23h` badge and "Deletes in …" line), or null. */
private fun expiry(m: MessageFfi): uniffi.cl_ffi.ExpiryLabelsFfi? =
    m.expiresAtMs?.let { uniffi.cl_ffi.expiryLabels(it - System.currentTimeMillis()) }

/** Desktop shows the grouped-row countdown on HOVER only; a phone has no hover, so it would label every row. Only an imminent deletion (or a due one, "!") is worth a permanent mark; the rest is in the message's sheet. */
private fun gutterExpiry(m: MessageFfi): uniffi.cl_ffi.ExpiryLabelsFfi? =
    m.expiresAtMs?.takeIf { it - System.currentTimeMillis() < 3_600_000L }?.let { uniffi.cl_ffi.expiryLabels(it - System.currentTimeMillis()) }

private val ExpiryStyle = androidx.compose.ui.text.TextStyle(fontFamily = Cl.Fonts.mono, fontWeight = androidx.compose.ui.text.font.FontWeight(600), fontSize = 10.5.sp, lineHeight = 14.sp)

private enum class ServerSave { Hidden, Save, Remove, Pinned }
private const val MANAGE_MESSAGES = 262144uL      // 1 shl 18
private const val ATTACH_FILES = 1048576uL     // 1 shl 20
private const val SAVE_MESSAGES = 1073741824uL // 1 shl 30

private fun canToggleSave(m: MessageFfi) = !m.placeholder && m.kind in setOf("text", "attachment", "klipy_gif", "server_invite") && m.status != "failed" && m.status != "pending"
// Imported history is never editable, not even by the importer (the server refuses it too).
private fun canEdit(m: MessageFfi) = m.isMine && m.imported == null && m.kind == "text" && m.status == "sent" && !m.placeholder && stickerOf(m) == null

/** The sticker a text message carries (stickers ride a `text` message; desktop never edits one). Cheap for every other row. */
internal fun stickerOf(m: MessageFfi): uniffi.cl_ffi.StickerFfi? = if (m.kind == "text" && m.contentJson.contains("\"sticker\"")) uniffi.cl_ffi.stickerFromContent(m.contentJson) else null

@Composable
private fun kotlinx.coroutines.flow.StateFlow<String>.collectAsStateCompat() = collectAsState()

@Composable
private fun DateDivider(label: String) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Box(Modifier.weight(1f).heightIn(min = 1.dp, max = 1.dp).background(Cl.Colors.border))
        ClText(label, Cl.Roles.rowMeta, ClTone.Tertiary)
        Box(Modifier.weight(1f).heightIn(min = 1.dp, max = 1.dp).background(Cl.Colors.border))
    }
}

// Desktop row metrics (ChatPane.tsx:7775, 7895-7915, 8020): body 15 px at "normal" line height,
// name 14 px semibold leading-tight, time 11 px faint.
private val BodyBase = Cl.Roles.body.copy(lineHeight = 20.5.sp)
// Accessibility: message text size (× the OS font scale, bounded), line and letter spacing (design/A11y.kt).
private val BodyStyle: TextStyle get() = chat.cipherline.nativeapp.design.A11y.messageStyle(BodyBase)
private val NameStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(600), fontSize = 14.sp, lineHeight = 17.5.sp)
private val TimeStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(400), fontSize = 11.sp, lineHeight = 15.sp)
private val EditedStyle = TextStyle(fontFamily = Cl.Fonts.nunito, fontStyle = FontStyle.Italic, fontSize = 10.sp, lineHeight = 14.sp)

@OptIn(ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
internal fun MessageRow(
    item: FeedItem.Row,
    zone: ZoneId,
    today: LocalDate,
    highlighted: Boolean,
    arriving: Boolean,
    interactive: Boolean,
    onTap: () -> Unit,
    onDoubleTap: () -> Unit,
    onLongPress: () -> Unit,
    onReaction: (String, Boolean) -> Unit,
    /** A tap while the keyboard is open (rows are not [interactive]): close the keyboard. */
    onKeyboardTap: () -> Unit = {},
    onQuote: () -> Unit,
    onRetry: () -> Unit,
    onDiscard: () -> Unit,
    onReply: () -> Unit,
    onSaveFile: () -> Unit,
    onOpenImage: (android.graphics.Bitmap) -> Unit,
    serverId: String? = null,
    /** Saved to the server (desktop's amber Archive glyph, after the pin). */
    archived: Boolean = false,
) {
    chat.cipherline.nativeapp.core.RecompProbe("MessageRow")
    val m = item.m
    val context = LocalContext.current
    val reduce = LocalReduceMotion.current
    if (m.placeholder) { PlaceholderRow(m, item.run, serverId != null); return }
    if (m.kind == "call_key") { CallBarRow(m); return }
    if (m.kind == "system") { SystemRow(m); return }
    // perf-1: "Today at 3:45 PM" was rebuilt (an Instant.parse + a fresh DateFormat) up to three times for EVERY row on every recomposition, header or not.
    val timeText = remember(m.shownAt, zone, today) { headerTime(m.shownAt, zone, today, context) }   // (Discord import: the time it was sent on the source app; else orderAt)
    val bodyDisplay = remember(m.bodyText) { m.bodyText?.let(RowFacts::display) }   // perf-1: the screen-reader text was an uncached FFI parse per row per recomposition (scroll-perf: cached by text, warmed off the main thread)

    ScrollPerf.row()
    // Arrival drift: fade + 10 pt rise over 450 ms, for messages that arrive (or you send) while you watch.
    // scroll-perf: two Animatables and two coroutines were created for EVERY row that scrolled into view; a row that is neither arriving nor highlighted needs neither.
    val drift = remember { if (arriving && !reduce) Animatable(0f) else null }
    if (drift != null) LaunchedEffect(Unit) { drift.animateTo(1f, tween(450, easing = chat.cipherline.nativeapp.design.ClEase.decelerate)) }
    val flash = remember(highlighted) { if (highlighted) Animatable(0f) else null }
    if (flash != null) LaunchedEffect(highlighted) {
        flash.animateTo(1f, tween(if (reduce) 0 else 140)); flash.animateTo(0f, tween(if (reduce) 0 else 700, 1000))
    }

    val name = m.authorName ?: if (m.isMine) "You" else "Unknown User"
    // Discord import: an UNCLAIMED imported author is never a profile link; tapping the name or picture opens "Not on Cipherline yet".
    val importedUnclaimed = m.imported?.takeIf { it.claimedUserId == null }
    var importedCard by remember(m.id) { mutableStateOf(false) }
    if (importedCard && importedUnclaimed != null) ImportedAuthorSheet(importedUnclaimed, serverId) { importedCard = false }
    // Accessibility → Message spacing: Compact tightens every row (24 dp pictures, smaller gutters; desktop readability.css).
    val compact = chat.cipherline.nativeapp.design.A11y.compact
    val undelivered = rememberUndelivered(m)
    val sticker = remember(m.id, m.contentJson) { stickerOf(m) }
    val unknown = m.kind !in setOf("text", "placeholder", "attachment", "klipy_gif", "safety_number", "server_invite", "pro_gift")
    // perf-2: the countdown labels are hour-rounded; computing them (an FFI call) in the accessibility label AND the header on every recomposition of every
    // row was per-row FFI churn. Same function, same inputs, recomputed when the row's expiry or the minute changes.
    val exp = remember(m.expiresAtMs, System.currentTimeMillis() / 60_000L) { expiry(m) }
    val label = buildString {
        append(name); append(", "); append(timeText); append(". ")
        append(sticker?.let { "Sticker: ${it.name}" } ?: bodyDisplay ?: m.attachment?.let { "Attachment ${it.filename}" } ?: m.klipy?.let { "GIF ${it.title ?: ""}" } ?: if (unknown) "Message that needs a newer version of Cipherline" else "")
        if (m.pinned) append(". Pinned") else if (m.saveGlyph) append(". Saved") else exp?.let { append(". "); append(it.verbose) }
        if (undelivered) append(". Message not delivered")
    }

    // Desktop's `mentionsMe`: a message that pings you (your name, @everyone, @here) gets a soft
    // glow wash, inset from the row edges.
    val pinged = remember(m.id, m.bodyText) { m.imported == null && RowWarm.pingsMe(m, serverId) }
    Box(Modifier.fillMaxWidth()) {
    Row(
        Modifier.fillMaxWidth()
            .then(if (pinged) Modifier.drawBehind {
                val inset = 4.dp.toPx()
                drawRoundRect(Cl.Colors.glow.copy(alpha = 0.08f), androidx.compose.ui.geometry.Offset(inset, 0f), androidx.compose.ui.geometry.Size(size.width - inset * 2, size.height), androidx.compose.ui.geometry.CornerRadius(6.dp.toPx()))
            } else Modifier)
            .then(if (drift != null) Modifier.graphicsLayer { alpha = drift.value; translationY = (1f - drift.value) * 10.dp.toPx() } else Modifier)
            .then(if (flash != null) Modifier.drawBehind { drawRect(Cl.Colors.lumeTint.copy(alpha = 0.12f * flash.value)) } else Modifier)
            .then(
                if (interactive) Modifier.pointerInput(m.id, m.saved, m.status) {
                    detectTapGestures(onTap = { onTap() }, onDoubleTap = { onDoubleTap() }, onLongPress = { onLongPress() })
                } else Modifier.pointerInput(m.id) {
                    // Keyboard open (usability U5): a long press still opens the message actions —
                    // it used to do nothing but close the keyboard on lift, so replying to a message
                    // while typing took two long presses. A tap still only closes the keyboard.
                    detectTapGestures(onTap = { onKeyboardTap() }, onLongPress = { onLongPress() })
                },
            )
            .semantics(mergeDescendants = true) {
                contentDescription = label
                customActions = buildList {
                    add(CustomAccessibilityAction("Message actions") { onLongPress(); true })
                    add(CustomAccessibilityAction("Reply") { onReply(); true })
                    if (canToggleSave(m)) add(CustomAccessibilityAction(if (m.saved) "Unsave message" else "Save message") { onTap(); true })
                    if (canEdit(m)) add(CustomAccessibilityAction("Edit") { onDoubleTap(); true })
                    if (undelivered) { add(CustomAccessibilityAction("Retry") { onRetry(); true }); add(CustomAccessibilityAction("Discard") { onDiscard(); true }) }
                }
            }
            .padding(start = if (compact) 10.dp else 12.dp, end = 8.dp, top = if (item.header) chat.cipherline.nativeapp.design.A11y.groupGap + (if (compact) 1.dp else 2.dp) else if (compact) 1.dp else 2.dp, bottom = if (compact) 1.dp else 2.dp),
        horizontalArrangement = Arrangement.spacedBy(if (compact) 8.dp else 12.dp),
    ) {
        // Avatar on a header row; on a grouped row the 36 pt gutter holds the status glyph, centred.
        Box(Modifier.width(if (compact) 24.dp else 40.dp).then(if (item.header) Modifier.padding(top = if (compact) 1.dp else 2.dp) else Modifier.heightIn(min = 20.dp)), contentAlignment = if (item.header) Alignment.TopCenter else Alignment.CenterEnd) {
            // Tap anyone's avatar, including your own, to open their profile (owner rule O1).
            // sheets-avatars (owner 2026-11-20): in chat an animated profile picture is its still first frame (no decode runs).
            if (item.header && importedUnclaimed != null) ImportedAvatar(importedUnclaimed, if (compact) 24.dp else 40.dp,
                Modifier.semantics { contentDescription = "About ${importedUnclaimed.name}"; role = Role.Button }.clickable { importedCard = true })
            else if (item.header) CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalAvatarAnimates provides false) {
                ClAvatar(m.authorUserId ?: m.id, name, if (compact) 24.dp else 40.dp, modifier = Modifier.clip(CircleShape)
                .semantics { contentDescription = "$name, open profile" }
                .combinedClickable(enabled = m.authorUserId != null, onClick = { ProfileNav.open(m.authorUserId) },
                    // ui-3 #12: hold a person in a server = their member card (Roles, nickname, moderation), as in the member list.
                    onLongClick = if (serverId != null && m.authorUserId != null) ({ MemberCardNav.card(serverId, m.authorUserId!!) }) else null))
            }
            else if (m.pinned) ClIcon(ClIcons.Pin, 12.dp, Cl.Colors.muted)
            else if (archived) ClIcon(ClIcons.Archive, 12.dp, Cl.Semantic.warm)
            else if (m.saveGlyph) ClIcon(ClIcons.SaveFloppy, 12.dp, Cl.Colors.muted)
            else gutterExpiry(m)?.let { ClText(it.compact, ExpiryStyle, ClTone.Tertiary, maxLines = 1) }
        }
        Column(Modifier.weight(1f)) {
            if (item.header) {
                // a11y audit: at a large font the name was squeezed to "…" by the time and countdown; they now wrap under it.
                androidx.compose.foundation.layout.FlowRow(Modifier.padding(bottom = 2.dp), itemVerticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (importedUnclaimed != null) {
                        ClText(name, NameStyle, color = Cl.Colors.text, maxLines = 1, modifier = Modifier.weight(1f, fill = false)
                            .semantics { role = Role.Button; contentDescription = "$name, not on Cipherline yet" }.clickable { importedCard = true })
                        importedUnclaimed.suffix?.let { ClText("· $it", TimeStyle, ClTone.Tertiary, maxLines = 1) }
                    } else
                    RoleNameText(name, NameStyle, color = readableNameColor(LocalChannelColors.current.member[m.authorUserId]?.let(::parseHexColor)) ?: Cl.Colors.text,
                        primary = LocalChannelColors.current.member[m.authorUserId]?.let(::parseHexColor), secondary = LocalChannelColors.current.secondary[m.authorUserId]?.let(::parseHexColor),
                        maxLines = 1, modifier = Modifier.weight(1f, fill = false)
                        .then(if (serverId != null && m.authorUserId != null) Modifier.combinedClickable(onClick = { ProfileNav.open(m.authorUserId) }, onLongClick = { MemberCardNav.card(serverId, m.authorUserId!!) }) else Modifier))
                    ClText(timeText, TimeStyle, ClTone.Tertiary, maxLines = 1)
                    if (m.edited || m.imported?.edited == true) ClText("(edited)", EditedStyle, ClTone.Tertiary)
                    if (m.pinned) ClIcon(ClIcons.Pin, 12.dp, Cl.Colors.muted)
                    else if (archived) ClIcon(ClIcons.Archive, 12.dp, Cl.Semantic.warm)
                    else if (m.saveGlyph) ClIcon(ClIcons.SaveFloppy, 12.dp, Cl.Colors.muted)
                    // Desktop's header badge: time left before the retention sweep removes it. A phone has no
                    // hover tooltip and a bare "12mo" beside the time read as "12 months ago" (usability2 #9):
                    // the clock marks it as a countdown, and TalkBack reads "Deletes in …".
                    else exp?.let { x ->
                        Row(Modifier.semantics(mergeDescendants = true) { contentDescription = x.verbose }, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                            ClIcon(ClIcons.Clock, 10.dp, Cl.Colors.faint)
                            ClText(x.compact, ExpiryStyle, ClTone.Tertiary, maxLines = 1)
                        }
                    }
                }
            }
            if (m.replyToId != null) ReplyQuote(m, serverId != null, onQuote)
            // Explicit images (desktop useExplicitVerdict): read the sender's label only. Unlabelled rows never reach the core.
            val explicitView = remember(m.contentJson, Explicit.settings, serverId) { Explicit.view(m.contentJson, serverId, m.conversationId) }
            Box(if (m.status == "pending") Modifier.graphicsLayer { alpha = 0.62f } else Modifier) {
                when {
                    // A sticker (desktop StickerMessage): the image at 160, no text, no card chrome. Its text is only the fallback older clients show.
                    sticker != null -> Row(verticalAlignment = Alignment.Bottom) {
                        // Explicit images (D3a): the sender's label decides; a blurred / blocked sticker is inert.
                        ExplicitGuard(explicitView, m.id, "sticker", Modifier.padding(top = 2.dp), onLongPress) { StickerMessage(sticker, onLongPress) }
                        if (m.status == "failed") UndeliveredDisc(onRetry, onDiscard, failureReason(m.id), "Sticker")
                    }
                    m.kind == "text" -> {
                        val text = m.bodyText ?: ""
                        val raw = m.bodyRaw ?: text
                        // Past 3 000 characters: desktop's collapsed preview + footer (LongMessage).
                        val long = remember(raw) { RowFacts.longMessage(raw) }
                        val scale = remember(raw, long) { if (long != null) 1f else RowFacts.jumbo(raw) }   // perf-1: a pure function of the text; was an FFI call per recomposition
                        val style = if (scale > 1f) BodyStyle.copy(fontSize = BodyStyle.fontSize * scale, lineHeight = BodyStyle.fontSize * scale * (when (scale) { 3f -> 1.1f; 2f -> 1.15f; else -> 1.2f })) else BodyStyle
                        Column {
                        // A message that is only an invite link shows just the card; one that is only a media link hides its text ONLY while
                        // the picture really rendered (desktop 2026-11-24 "never an invisible message").
                        if (!m.hideText && !(m.bareMedia && EmbedRendered.has("${m.id}|${m.bodyText?.trim() ?: ""}"))) Row(verticalAlignment = Alignment.Bottom) {
                            // The sender's card style around the BODY only (desktop MessageCard): name, time, reply quote, embeds and
                            // reactions stay outside. "Show plain" (long-press, this session) draws it plain.
                            MessageCard(if (m.id in ShownPlain.ids) null else m.card, Modifier.weight(1f, fill = false)) {
                                if (long != null) LongMessageBody(m.id, raw, long, name, timeText, Modifier, m.contentJson)
                                else MessageText(raw, style, contentJson = m.contentJson)
                            }
                            if (!item.header && m.edited) ClText("(edited)", EditedStyle, color = Cl.Colors.text.copy(alpha = 0.4f), modifier = Modifier.padding(start = 8.dp))
                            if (m.status == "failed") UndeliveredDisc(onRetry, onDiscard, failureReason(m.id), displayText(raw), copyText = m.bodyText)
                        }
                        androidx.compose.runtime.CompositionLocalProvider(EmbedRendered.LocalRow provides m.id) { MessageEmbeds(m.embeds, onLongPress) }
                        }
                    }
                    // Desktop SafetyNumberEmbed.
                    m.kind == "safety_number" -> SafetyCard(m, m.conversationId, name)
                    // Desktop ServerInviteEmbed for a `server_invite` message.
                    m.kind == "server_invite" -> m.inviteCode?.let { InviteCard(it) } ?: ClText("This invite couldn’t be shown.", Cl.Roles.body, ClTone.Tertiary)
                    // Gift Pro card (desktop GiftCardEmbed): the gift id only; state is read from the server (GiftCard.kt).
                    m.kind == "pro_gift" -> uniffi.cl_ffi.giftIdFromContent(m.contentJson)?.let { GiftCard(it, m.isMine, name) } ?: ClText("This gift couldn’t be shown.", Cl.Roles.body, ClTone.Tertiary)
                    // A KLIPY GIF reference (desktop KlipyGifEmbed).
                    m.kind == "klipy_gif" -> Row(verticalAlignment = Alignment.Bottom) {
                        ExplicitGuard(explicitView, m.id, "GIF", onLongPress = onLongPress) { KlipyGifMessage(m.klipy, onLongPress) }
                        if (m.status == "failed") UndeliveredDisc(onRetry, onDiscard, failureReason(m.id), "GIF")
                    }
                    m.kind == "attachment" && m.attachment != null -> Row(verticalAlignment = Alignment.Bottom) {
                        Box(Modifier.weight(1f, fill = false)) {
                            ExplicitGuard(explicitView, m.id, "image", onLongPress = onLongPress) {
                                AttachmentBody(m, m.attachment!!, onLongPress = onLongPress, onSave = onSaveFile, onOpenImage = onOpenImage, onDiscard = onDiscard)
                            }
                        }
                        if (m.status == "failed") UndeliveredDisc(onRetry, onDiscard, failureReason(m.id), m.attachment?.filename)
                    }
                    else -> Column {
                        m.bodyText?.let { ClText(it, BodyStyle, color = Cl.Colors.text.copy(alpha = 0.9f)) }
                        ClText("This message needs a newer version of Cipherline.", Cl.Roles.caption, ClTone.Tertiary)
                    }
                }
            }
            if (m.status == "pending") PendingCaption(m, onRetry, onDiscard)
            // A failed reaction shows on the message, as a red chip (desktop); see ReactionFailure.kt.
            val rxFailures = ReactionFailures.forMessage(m.id)
            if (m.reactions.isNotEmpty() || rxFailures.isNotEmpty()) {
                // A reaction added while the row is on screen pops in; a removed one shrinks away.
                val rx = rememberReactionMotion(m.id, m.reactions)
                FlowRow(Modifier.padding(top = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    for ((r, leaving) in rx.merged(m.reactions)) androidx.compose.runtime.key(r.emoji) {
                        val bad = rxFailures.firstOrNull { it.emoji == r.emoji }
                        if (leaving) rx.Leaving(r.emoji) { ReactionPill(r.emoji, r.count.toInt(), r.mine, r.names) {} }
                        else Box(Modifier.popIn(enabled = r.emoji !in rx.initial)) {
                            if (bad != null) FailedReactionChip(m.conversationId, bad, r.count.toInt()) else ReactionPill(r.emoji, r.count.toInt(), r.mine, r.names) { onReaction(r.emoji, r.mine) }
                        }
                    }
                    for (f in rxFailures) if (m.reactions.none { it.emoji == f.emoji }) FailedReactionChip(m.conversationId, f, 1)
                }
            }
            // Desktop's read receipt: under your newest message the other person has read (DMs).
            if (m.seen) ClText("Seen", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.sp, lineHeight = 14.sp), ClTone.Tertiary, modifier = Modifier.padding(top = 2.dp))
        }
    }
    }
}

/** Desktop "Show plain" for single messages: remembered for this session only, never persisted. */
object ShownPlain {
    val ids = androidx.compose.runtime.mutableStateListOf<String>()
    fun set(id: String, plain: Boolean) { ids.remove(id); if (plain) ids.add(id) }
}

/** Long messages the user expanded inline, for this session (desktop longMessageExpansion, capped). */
private object LongExpansion {
    val ids = androidx.compose.runtime.mutableStateListOf<String>()
    fun set(id: String, open: Boolean) { ids.remove(id); if (open) { ids.add(id); if (ids.size > 500) ids.removeAt(0) } }
}

/**
 * Desktop LongMessage: the preview, then "Long message · N characters · ~M min read" with
 * Expand / Collapse and Open full screen. The full text is only laid out when asked for.
 */
@Composable
private fun LongMessageBody(id: String, raw: String, long: uniffi.cl_ffi.LongMessageFfi, sender: String, time: String, modifier: Modifier, contentJson: String? = null) {
    val open = id in LongExpansion.ids
    var reader by remember { mutableStateOf(false) }
    Column(modifier) {
        // ux-polish: the content goes along so its `#channel` links resolve (they were plain text here).
        MessageText(if (open) raw else long.preview + "…", BodyStyle, contentJson = contentJson, truncated = !open)
        Column(Modifier.padding(top = 6.dp).semantics { contentDescription = long.label }) {
            ClText(long.label, Cl.Roles.caption, ClTone.Tertiary)
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ClButton(if (open) "Collapse" else "Expand", { LongExpansion.set(id, !open) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                ClButton("Open full screen", { reader = true }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Expand)
            }
        }
    }
    // The full-screen reader shows the message plain (desktop: cards draw only in the chat row).
    if (reader) androidx.compose.runtime.CompositionLocalProvider(LocalCardInk provides null) { LongMessageReader(raw, sender, "$time · ${long.stats}", contentJson) { reader = false } }
}

/** Desktop's full-screen reader: sender, time and stats, the whole text, Copy and Close. */
@Composable
private fun LongMessageReader(raw: String, sender: String, subtitle: String, contentJson: String? = null, onClose: () -> Unit) {
    val context = LocalContext.current
    var copied by remember { mutableStateOf(false) }
    androidx.compose.ui.window.Dialog(onDismissRequest = onClose, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
        Column(Modifier.fillMaxSize().background(Cl.Colors.abyss).systemBarsPadding().semantics { contentDescription = "Message from $sender" }) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    ClText(sender, Cl.Roles.modalTitle, maxLines = 1)
                    ClText(subtitle, Cl.Roles.caption, ClTone.Tertiary, maxLines = 2)
                }
                ClButton(null, onClose, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Close, iconOnly = true, contentDescription = "Close full message")
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(Cl.Colors.border))
            Box(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp).semantics { contentDescription = "Full message text" }) {
                androidx.compose.foundation.text.selection.SelectionContainer { MessageText(raw, BodyStyle, contentJson = contentJson) }
            }
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText(if (copied) "Copied to clipboard" else "", Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.weight(1f))
                ClButton("Copy", {
                    val cm = context.getSystemService(android.content.Context.CLIPBOARD_SERVICE) as android.content.ClipboardManager
                    cm.setPrimaryClip(android.content.ClipData.newPlainText("Message", uniffi.cl_ffi.textSegments(raw, null).joinToString("") { seg ->
                        when (seg) { is uniffi.cl_ffi.TextSegmentFfi.Text -> seg.text; is uniffi.cl_ffi.TextSegmentFfi.UserMention -> "@" + seg.label; is uniffi.cl_ffi.TextSegmentFfi.RoleMention -> "@" + seg.label; is uniffi.cl_ffi.TextSegmentFfi.Emoji -> ":" + seg.name + ":" }
                    }))
                    copied = true
                }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, icon = ClIcons.Copy)
                ClButton("Close", onClose, size = ClButtonSize.Sm)
            }
        }
    }
}

/** [pageable]: a server channel can still fetch an original that is not on the phone, so "missing" there reads as plain "Original message" (desktop). */
@Composable
private fun ReplyQuote(m: MessageFfi, pageable: Boolean, onTap: () -> Unit) {
    val shape = RoundedCornerShape(8.dp)
    val state = m.replyToState
    val gone = state == "deleted" || (state == "missing" && !pageable)
    val line = when {
        state == "deleted" -> "Original message was deleted"
        state == "missing" -> if (pageable) "Original message" else "Original message unavailable"
        else -> m.replyToSnippet?.takeIf { it.isNotBlank() } ?: "Original message"
    }
    val who = if (gone) null else m.replyToAuthor?.takeIf { it.isNotBlank() }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.padding(bottom = 4.dp).heightIn(min = 48.dp).background(Cl.Colors.bright.copy(alpha = 0.03f), shape)
            .clip(shape)
            .clickable(remember { MutableInteractionSource() }, null, onClick = onTap)
            .semantics(mergeDescendants = true) { contentDescription = "Reply to ${who ?: "a message"}: $line. Double tap to jump to it." }
            .graphicsLayer { alpha = if (gone) 0.55f else 0.8f },
    ) {
        Box(Modifier.width(2.dp).height(30.dp).background(Cl.Colors.lume.copy(alpha = 0.5f)))
        Column(Modifier.padding(horizontal = 8.dp, vertical = 6.dp)) {
            if (who != null) ClText(who, chat.cipherline.nativeapp.design.A11y.messageSized(TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight.Bold, fontSize = 11.sp, lineHeight = 14.sp)), color = Cl.Colors.lume, maxLines = 1)
            ClText(
                line,
                chat.cipherline.nativeapp.design.A11y.messageSized(TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 12.sp, lineHeight = 16.sp, fontStyle = if (gone) FontStyle.Italic else FontStyle.Normal)), color = Cl.Colors.text, maxLines = 1,
            )
        }
    }
}

/** Desktop's "Reacted" card: centred above the pill, or below it near the top of the screen. */
private object AbovePill : androidx.compose.ui.window.PopupPositionProvider {
    override fun calculatePosition(anchorBounds: androidx.compose.ui.unit.IntRect, windowSize: androidx.compose.ui.unit.IntSize, layoutDirection: androidx.compose.ui.unit.LayoutDirection, popupContentSize: androidx.compose.ui.unit.IntSize): androidx.compose.ui.unit.IntOffset {
        val gap = 16
        val x = (anchorBounds.left + anchorBounds.width / 2 - popupContentSize.width / 2).coerceIn(16, (windowSize.width - popupContentSize.width - 16).coerceAtLeast(16))
        val above = anchorBounds.top - popupContentSize.height - gap
        return androidx.compose.ui.unit.IntOffset(x, if (above > 200) above else anchorBounds.bottom + gap)
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun ReactionPill(emoji: String, count: Int, mine: Boolean, names: List<String>, onTap: () -> Unit) {
    val shape = CircleShape
    var who by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.heightIn(min = 28.dp).widthIn(min = 48.dp)
                .background(if (mine) Cl.Colors.lume.copy(alpha = 0.15f) else Cl.Colors.bright.copy(alpha = 0.04f), shape)
                .border(1.dp, if (mine) Cl.Colors.lume.copy(alpha = 0.3f) else Cl.Colors.border.copy(alpha = 0.4f), shape)
                .semantics {
                    contentDescription = "${PersonalEmojis.parseToken(emoji)?.let { ":${it.first}:" } ?: emoji}, $count${if (mine) ", including you" else ""}"
                    customActions = listOf(CustomAccessibilityAction("Who reacted") { who = true; true })
                }
                // Tap toggles yours; long-press lists who reacted (desktop's hover "Reacted" card).
                .combinedClickable(onClick = onTap, onLongClick = { who = true })
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp, Alignment.CenterHorizontally),
        ) {
            EmojiGlyph(emoji, 20.dp, TextStyle(fontSize = 18.sp, lineHeight = 22.sp))
            chat.cipherline.nativeapp.design.ClRolling(count) { n ->
                ClText("$n", TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 12.5.sp, lineHeight = 16.sp), color = if (mine) Cl.Colors.lume else Cl.Colors.muted)
            }
        }
        if (who) androidx.compose.ui.window.Popup(
            popupPositionProvider = AbovePill,
            onDismissRequest = { who = false },
            properties = androidx.compose.ui.window.PopupProperties(focusable = true),
        ) {
            val card = RoundedCornerShape(10.dp)
            Column(
                Modifier.widthIn(min = 120.dp, max = 220.dp)
                    .background(Cl.Colors.deep, card).border(1.dp, Cl.Colors.bright.copy(alpha = 0.10f), card)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                ClText(emoji, TextStyle(fontSize = 22.sp, lineHeight = 28.sp))
                ClText("Reacted", TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 11.sp, lineHeight = 14.sp, letterSpacing = 0.55.sp), ClTone.Tertiary, uppercase = true, modifier = Modifier.padding(bottom = 4.dp))
                for (n in names) ClText(n, TextStyle(fontFamily = Cl.Fonts.nunito, fontSize = 13.sp, lineHeight = 17.sp), color = Cl.Colors.text, align = TextAlign.Center)
            }
        }
    }
}

@Composable
private fun PlaceholderPill(m: MessageFfi) {
    val reason = runCatching { org.json.JSONObject(m.contentJson).optString("reason") }.getOrDefault("")
    val text = when (reason) {
        "undecryptable" -> "A message couldn’t be decrypted on this device"
        "waiting_key" -> "Couldn't decrypt — waiting on this channel's key"
        else -> "A message couldn’t be shown"
    }
    Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
        Row(
            Modifier.background(Cl.Colors.glow.copy(alpha = 0.10f), CircleShape).border(1.dp, Cl.Colors.glow.copy(alpha = 0.3f), CircleShape).padding(horizontal = 12.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            ClIcon(ClIcons.Encrypted, 13.dp, Cl.Colors.glow)
            ClText(text, Cl.Roles.rowMeta, ClTone.Warm)
        }
    }
}

@Composable
private fun Composer(
    draft: String,
    onDraft: (String) -> Unit,
    mode: Mode,
    onCancel: () -> Unit,
    onSend: () -> Unit,
    focusRequester: FocusRequester,
    staged: List<StagedFile>,
    onAttach: (() -> Unit)?,
    onRemoveStaged: (Int) -> Unit,
    onEmoji: () -> Unit,
    onPaste: (List<android.net.Uri>) -> Unit = {},
    onEmojiPress: () -> Unit = {},
    placeholder: String = "Message…",
    caret: ComposerCaret? = null,
    cooldown: Int = 0,
    slowLeftMs: Long = 0,
    sendBlocked: Boolean = false,
    onTruncated: (Int) -> Unit = {},
    onArrowUp: (() -> Boolean)? = null,
    panel: ComposerFormatState = remember { ComposerFormatState() },
    attach: AttachActions? = null,
    onStyles: (() -> Unit)? = null,
    previews: (@Composable () -> Unit)? = null,
) {
    var focused by remember { mutableStateOf(false) }
    // The field keeps its own cursor; when the app rewrites the text (an @ pick, an
    // edit starting, send clearing it) the cursor goes to the end, not where it was.
    var field by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(draft, androidx.compose.ui.text.TextRange(draft.length))) }
    if (field.text != draft) {
        val at = (caret?.forced ?: draft.length).coerceIn(0, draft.length)
        caret?.forced = null
        field = androidx.compose.ui.text.input.TextFieldValue(draft, androidx.compose.ui.text.TextRange(at))
        caret?.pos = at
    }
    // A formatting tool's edit: new text AND selection (the wrapped words stay selected, or the caret sits inside the new pair).
    val applyEdit: (androidx.compose.ui.text.input.TextFieldValue) -> Unit = { nv -> field = nv; caret?.pos = nv.selection.end; if (nv.text != draft) onDraft(nv.text) }
    // A27 (desktop composerFun): ALL CAPS glow, the disabled-send tap-spam bubble, the big-paste chip.
    val loud = rememberIoKeyed(draft) { Core.engine.composerIsLoud(draft) } ?: false
    // Easter eggs (achievements lane): ALL CAPS inflating the field, and the late-night idle line being shown.
    LaunchedEffect(loud) { if (loud) Eggs.found("caps-inflate") }
    LaunchedEffect(placeholder) { if (lateNightPlaceholder() == placeholder) Eggs.found("late-night") }
    // Playful touches (desktop ChatPane eggs): one owned placeholder slot (`flash`, 2.4 s), the send plane's crash, the paperclip's shrug,
    // the top-of-the-hour chime. Counters live in memory, like desktop's refs.
    val egg = remember { ComposerEggs() }
    LaunchedEffect(egg.flashSeq) { if (egg.flash != null) { delay(2400); egg.clearFlash() } }
    val crashP = remember { androidx.compose.animation.core.Animatable(1f) }
    val shrugP = remember { androidx.compose.animation.core.Animatable(1f) }
    LaunchedEffect(egg.crashSeq) { if (egg.crashSeq > 0) { crashP.snapTo(0f); crashP.animateTo(1f, androidx.compose.animation.core.tween(850, easing = androidx.compose.animation.core.LinearEasing)) } }
    LaunchedEffect(egg.shrugSeq) { if (egg.shrugSeq > 0) { shrugP.snapTo(0f); shrugP.animateTo(1f, androidx.compose.animation.core.tween(700, easing = androidx.compose.animation.core.LinearEasing)) } }
    val shownPlaceholder = egg.flash ?: placeholder
    val onSendT = { val had = mode !is Mode.Edit && (draft.isNotBlank() || staged.isNotEmpty()); if (had) egg.sent(); onSend(); if (had) egg.afterSend() }
    val onRemoveStagedT: (Int) -> Unit = { onRemoveStaged(it); egg.removedStaged() }
    var spam by remember { mutableStateOf<uniffi.cl_ffi.SpamReactionFfi?>(null) }
    var pasteChip by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(spam) { spam?.let { delay(it.ms.toLong()); spam = null } }
    LaunchedEffect(pasteChip) { if (pasteChip != null) { delay(2700); pasteChip = null } }
    LaunchedEffect(draft.isBlank()) { if (draft.isNotBlank()) { Core.engine.composerSendSpamReset(); spam = null } }
    Column(Modifier.fillMaxWidth().background(Cl.Colors.abyss).navigationBarsPadding().padding(horizontal = 10.dp, vertical = 8.dp)) {
        when (mode) {
            is Mode.Reply -> Banner(ClIcons.Reply, "Replying to", stickerOf(mode.m)?.let { "Sticker: ${it.name}" } ?: mode.m.bodyRaw?.let { uniffi.cl_ffi.formatPlain(it) } ?: mode.m.attachment?.filename ?: "message", onCancel)
            is Mode.Edit -> Banner(ClIcons.Edit, "Editing Message", null, onCancel)
            Mode.None -> {}
        }
        previews?.invoke()
        if (staged.isNotEmpty() && mode !is Mode.Edit) Box(Modifier.padding(bottom = 6.dp)) { StagedStrip(staged, onRemoveStagedT) }
        // The "^" panel sits above the text row (part of the composer, so it rides on top of the keyboard and nothing jumps).
        if (panel.open) ComposerPanel(panel, field, applyEdit, attach = if (mode !is Mode.Edit) attach else null, onStyles = onStyles)
        (spam?.line ?: pasteChip)?.let { ClText(it, Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.align(Alignment.End).padding(end = 8.dp, bottom = 4.dp)) }
        // The text field itself, shared by the plain pill and the styled card (msg-styles).
        @Composable
        fun Field(modifier: Modifier, textStyle: TextStyle, caretColor: Color) {
            BasicTextField(
                field, { v0 ->
                    // The newline key on a list line continues the list (desktop Shift+Enter).
                    val v = continueListOnNewline(field, v0) ?: v0
                    // Desktop's 100 000-character cap: the field simply stops growing.
                    val max = uniffi.cl_ffi.maxTextLength().toInt()
                    val it = if (v.text.length > max) v.copy(text = v.text.take(max), selection = androidx.compose.ui.text.TextRange(max)) else v
                    if (v.text.length > max && v.text.length > field.text.length + 1) onTruncated(maxOf(0, max - field.text.length))
                    else if (v.text.length - field.text.length >= 2000) Core.engine.composerBigPasteLine((v.text.length - field.text.length).toUInt(), System.currentTimeMillis() / 1000)?.let { pasteChip = it }
                    if (it.text != draft) { Moments.typed(); egg.typedTo(it.text) }
                    field = it; caret?.pos = it.selection.end; if (it.text != draft) onDraft(it.text)
                },
                textStyle = textStyle,
                // The markup styled in place: bold drawn bold, spoilers shaded, syntax faint (ComposerPanel.kt FormatVisual).
                visualTransformation = remember(panel.font) { FormatVisual(panel.font) },
                // Sentence caps for every message box (DM, channel, thread / reply and edit all use this field); no other options were set before.
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                cursorBrush = SolidColor(caretColor),
                modifier = modifier.focusRequester(focusRequester).onFocusChanged { focused = it.isFocused }.pasteImages(androidx.compose.ui.platform.LocalContext.current, onPaste)
                    .semantics { contentDescription = shownPlaceholder.removeSuffix("…").ifBlank { "Message" } }   // a11y baseline: TalkBack heard a bare "Edit box"
                    // C7: a hardware keyboard's Enter sends (Shift+Enter is a newline); touch
                    // keyboards insert a newline through the IME, not a key event.
                    .onPreviewKeyEvent { e ->
                        // Desktop's formatting shortcuts (Ctrl+B / I / U / E / K, Ctrl+Shift+X / C).
                        formatShortcut(e)?.let { a ->
                            val r = uniffi.cl_ffi.formatCompose(field.text, field.selection.min.toUInt(), field.selection.max.toUInt(), a)
                            applyEdit(androidx.compose.ui.text.input.TextFieldValue(r.value, androidx.compose.ui.text.TextRange(r.selStart.toInt(), r.selEnd.toInt())))
                            return@onPreviewKeyEvent true
                        }
                        if (e.type == androidx.compose.ui.input.key.KeyEventType.KeyDown && e.key == androidx.compose.ui.input.key.Key.DirectionUp && draft.isEmpty() && mode !is Mode.Edit && staged.isEmpty()) {
                            if (onArrowUp?.invoke() != true) egg.arrowUpNothing(); true
                        } else
                        if (e.type == androidx.compose.ui.input.key.KeyEventType.KeyDown && e.key == androidx.compose.ui.input.key.Key.Enter && !e.isShiftPressed) { onSendT(); true } else false
                    },
            )
        }
        // msg-styles (owner 2026-11-18, "1:1"): with a card style set, the message being written is drawn by the SAME card
        // renderer as the posted row (MessageCard), at the same place and width as the message column (row: 12 + 40 + 12 dp
        // in, 8 dp from the right edge; here inside the composer's 10 dp padding), in the row's body text style, live as you type.
        val composerCard = panel.card.preview.takeIf { onStyles != null }
        // Owner 2026-11-20: the card sits IN the control row (between the arrow and the emoji / send keys) — it used to sit above a row
        // of nothing but those keys, which left a band of blank space under the preview.
        @Composable
        fun StyledCard(modifier: Modifier) {
            val cardData = composerCard ?: return
            // iPhone bug check: with a style set, an empty composer and the keyboard hidden, a tap must focus the field and raise the keyboard;
            // the tiny empty field is not the whole card, so the card itself takes the tap (the field keeps its own).
            val kb = androidx.compose.ui.platform.LocalSoftwareKeyboardController.current
            Box(modifier.heightIn(max = 220.dp).clip(RoundedCornerShape(12.dp)).clickable(indication = null, interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }) { focusRequester.requestFocus(); kb?.show() }) {
                MessageCard(cardData, Modifier.semantics { contentDescription = "Message with a card style" }) {
                    val ink = LocalCardInk.current
                    val st = withCardInk(BodyStyle.rn().copy(color = ink?.color ?: Cl.Colors.text.copy(alpha = 0.9f)).let { b ->
                        MessageFonts.family(panel.font)?.let { b.copy(fontFamily = it, fontSize = b.fontSize * MessageFonts.adjust(panel.font), lineHeight = b.lineHeight * MessageFonts.adjust(panel.font)) } ?: b
                    }, ink)
                    if (draft.isEmpty()) ClText(shownPlaceholder, st, color = (ink?.color ?: Cl.Colors.text).copy(alpha = if (ink?.color != null) 0.78f else 0.58f), maxLines = 1)
                    Field(Modifier.heightIn(max = 180.dp), st, ink?.color ?: Cl.Colors.lume)
                }
            }
        }
        Row(verticalAlignment = Alignment.Bottom, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            // Owner 2026-11-17: the paperclip became a small up arrow — formatting tools + the attach actions (ComposerPanel.kt).
            ComposerArrowButton(panel, shrugDeg = egg.shrugDeg(shrugP.value))
            if (composerCard != null) StyledCard(Modifier.weight(1f).padding(bottom = 2.dp)) else {
            val shape = RoundedCornerShape(22.dp)
            Box(
                Modifier.weight(1f).heightIn(min = 44.dp, max = 110.dp)
                    .graphicsLayer { val k = if (loud) 1.012f else 1f; scaleX = k; scaleY = k }
                    .background(Cl.Colors.surface, shape)
                    .border(1.5.dp, if (loud) Cl.Colors.glow else if (focused) Cl.Colors.lume else Cl.Colors.border, shape)
                    .padding(horizontal = 16.dp, vertical = 11.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (draft.isEmpty()) ClText(shownPlaceholder, chat.cipherline.nativeapp.design.A11y.messageSized(Cl.Roles.fieldInput.copy(fontSize = 14.5.sp)), ClTone.Tertiary, maxLines = 1)   // usertest3: never "Message / …" on two lines
                Field(Modifier.fillMaxWidth(), chat.cipherline.nativeapp.design.A11y.messageStyle(Cl.Roles.fieldInput.copy(fontSize = 14.5.sp, lineHeight = 20.sp)).rn().copy(color = Cl.Colors.text).let { st ->
                    // The picked message font shows in the box (desktop's composer does too).
                    MessageFonts.family(panel.font)?.let { st.copy(fontFamily = it, fontSize = st.fontSize * MessageFonts.adjust(panel.font)) } ?: st
                }, Cl.Colors.lume)
            }
            }
            // Desktop's composer: attach · field · emoji · send.
            Box(
                Modifier.size(44.dp).clip(CircleShape).semantics { contentDescription = "Emoji" }.pressStarts(onEmojiPress).clickable(onClick = onEmoji),
                contentAlignment = Alignment.Center,
            ) { ClIcon(ClIcons.Emoji, 20.dp, Cl.Colors.muted) }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                // Desktop's near-limit counter ("10,000 left" from 90 % of the cap).
                uniffi.cl_ffi.charCounter(draft.length.toUInt())?.let { c ->
                    ClText(c.text, Cl.Roles.monoSm, if (c.full) ClTone.Careful else if (c.near) ClTone.Warm else ClTone.Tertiary, maxLines = 1,
                        modifier = Modifier.padding(bottom = 4.dp).semantics { if (c.full) contentDescription = "Character limit reached" })
                }
                // Desktop: a countdown replaces Send during the cooldown; a blocked link disables it.
                if (slowLeftMs > 0 && mode !is Mode.Edit) SlowmodeSendChip(slowLeftMs)
                else if (cooldown > 0) ClText("$cooldown", Cl.Roles.monoSm, ClTone.Warm, modifier = Modifier.size(44.dp).wrapContentSize(Alignment.Center).semantics { contentDescription = "You can send again in $cooldown seconds" })
                else {
                    val canSendNow = !sendBlocked && (draft.isNotBlank() || mode is Mode.Edit || staged.isNotEmpty())
                    Box {
                        // The crashing paper plane (desktop `icocrash`): the whole icon tumbles off and comes back.
                        Box(Modifier.graphicsLayer { val c = egg.crash(crashP.value); translationX = c.x * density; translationY = c.y * density; rotationZ = c.rot; alpha = c.alpha }) {
                            ClButton(null, onSendT, icon = ClIcons.Send, iconOnly = true, enabled = canSendNow, contentDescription = if (mode is Mode.Edit) "Save edit" else "Send")
                        }
                        if (egg.chime > 0) SendChime(egg.chime)
                        // Taps on the greyed-out Send count toward desktop's tap-spam reaction (and the empty-send crash).
                        // a11y baseline: invisible to TalkBack — it covered the (disabled) Send button with an unlabelled target.
                        if (!canSendNow && draft.isBlank()) Box(Modifier.matchParentSize().clearAndSetSemantics { }.clickable(indication = null, interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }) {
                            Core.engine.composerSendSpamTap(System.currentTimeMillis())?.let { spam = it; if (it.stage == "keys") Eggs.found("send-spam") }
                            egg.emptySend()
                        })
                    }
                }
            }
        }
    }
}

@Composable
private fun Banner(icon: chat.cipherline.nativeapp.design.ClIconData, title: String, snippet: String?, onCancel: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(start = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        ClIcon(icon, 14.dp, Cl.Colors.lume)
        ClText(listOfNotNull(title, snippet?.take(60)).joinToString(" · "), Cl.Roles.rowSub, ClTone.Secondary, maxLines = 1, modifier = Modifier.weight(1f))
        ClButton("Cancel", onCancel, variant = ClButtonVariant.Link, size = ClButtonSize.Sm, icon = ClIcons.Close)
    }
}

@Composable
private fun MessageSheet(
    m: MessageFfi,
    closer: chat.cipherline.nativeapp.design.ClSheetCloser,
    onReact: (String, Boolean) -> Unit,
    canReact: Boolean,
    canReply: Boolean,
    canDelete: Boolean,
    onReport: (() -> Unit)?,
    onMoreReactions: () -> Unit,
    onReply: () -> Unit,
    onEdit: () -> Unit,
    onCopy: () -> Unit,
    onSelectText: () -> Unit,
    onCopyId: () -> Unit,
    onSave: () -> Unit,
    onPin: (() -> Unit)?,
    serverSave: ServerSave,
    onServerSave: () -> Unit,
    onDelete: () -> Unit,
    onRetry: () -> Unit,
    onDiscard: () -> Unit,
    onDownload: () -> Unit,
    onCopyImage: () -> Unit,
    /** ui-3 #12: the author's roles (server channels, MANAGE_ROLES). */
    onRoles: (() -> Unit)? = null,
    /** msg-styles: "Add a style" / "Edit style" (own text message where styling is allowed). */
    onStyle: (() -> Unit)? = null,
    /** msg-styles: "Show plain" / "Show style" for this message, this session. */
    onShowPlain: (() -> Unit)? = null,
    onAboutImported: (() -> Unit)? = null,
    /** embeds-render: "Remove embed" on your own sent message (desktop's × on a sender-built preview). */
    onRemoveEmbed: ((String) -> Unit)? = null,
) {
    // State-only actions run at once (the result shows behind the sliding sheet); actions that
    // take focus or open another overlay run once the sheet is gone (design/Sheets.kt).
    fun act(f: () -> Unit) = closer.click(f)
    fun after(f: () -> Unit): () -> Unit = { closer.then(f) }
    // Usability U7: the sheet used to grow to the full screen height (a text message has ~10
    // actions), covering the message that was pressed. Capped at 60 % of the screen and scrolled,
    // the top of the thread — usually the pressed row — stays in view above the sheet.
    val maxH = (androidx.compose.ui.platform.LocalConfiguration.current.screenHeightDp * 0.6f).dp
    Column(Modifier.fillMaxWidth().heightIn(max = maxH).verticalScroll(rememberScrollState()).navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        // Preview card + status line.
        Column(Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(14.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            ClText(m.authorName ?: "Message", Cl.Roles.previewAuthor, ClTone.Secondary)
            ClText(stickerOf(m)?.let { "Sticker: ${it.name}" } ?: m.bodyRaw?.let { uniffi.cl_ffi.formatPlain(it) } ?: m.attachment?.filename ?: "", Cl.Roles.previewBody, maxLines = 2)
            when {
                m.pinned -> ClText("Pinned", Cl.Roles.rowMeta, ClTone.Tertiary)
                serverSave == ServerSave.Remove -> ClText("Saved to the server", Cl.Roles.rowMeta, ClTone.Tertiary)
                m.saveGlyph -> ClText("Saved", Cl.Roles.rowMeta, ClTone.Tertiary)
                else -> expiry(m)?.let { ClText(it.verbose, Cl.Roles.rowMeta, if (it.compact == "!") ClTone.Careful else ClTone.Tertiary) }
            }
        }
        if (m.status == "failed") {
            ClText("Message not delivered", Cl.Roles.sectionLabel, ClTone.Careful, uppercase = true, modifier = Modifier.padding(start = 8.dp, top = 6.dp))
            ClText(failureReason(m.id), Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp, bottom = 4.dp))
            SheetItem(ClIcons.Refresh, "Retry send", onClick = act(onRetry))
            SheetItem(ClIcons.Delete, "Discard", careful = true, onClick = act(onDiscard))
            if (!m.bodyText.isNullOrEmpty() && stickerOf(m) == null) SheetItem(ClIcons.Copy, "Copy Text", onClick = act(onCopy))
            return@Column
        }
        if (canReact) Row(Modifier.fillMaxWidth().padding(vertical = 6.dp), horizontalArrangement = Arrangement.SpaceEvenly) {
            for (e in QUICK_REACTIONS) {
                val mine = m.reactions.any { it.emoji == e && it.mine }
                Box(
                    Modifier.size(Cl.Geometry.ReactionKey.size.dp).background(if (mine) Cl.Colors.lume.copy(alpha = 0.15f) else Cl.Colors.surface, CircleShape)
                        .semantics { contentDescription = "React $e" }
                        .clickable(onClick = act { onReact(e, !mine) }),
                    contentAlignment = Alignment.Center,
                ) { ClText(e, TextStyle(fontSize = 22.sp, lineHeight = 26.sp), align = TextAlign.Center) }
            }
            // Desktop's "More": the full picker.
            Box(
                Modifier.size(Cl.Geometry.ReactionKey.size.dp).background(Cl.Colors.surface, CircleShape)
                    .semantics { contentDescription = "More reactions" }
                    .clickable(onClick = after(onMoreReactions)),
                contentAlignment = Alignment.Center,
            ) { ClIcon(ClIcons.React, 20.dp, Cl.Colors.muted) }
        }
        if (canReply) SheetItem(ClIcons.Reply, "Reply", onClick = after(onReply))
        if (canEdit(m)) SheetItem(ClIcons.Edit, "Edit", onClick = after(onEdit))
        // Desktop: each sender-built preview on your own message has "Remove embed" (an edit that leaves it out).
        onRemoveEmbed?.let { remove ->
            val sent = m.embeds.filterIsInstance<uniffi.cl_ffi.EmbedFfi.Sender>().filter { !it.embed.local }   // a local card is not the sender's
            for (x in sent) SheetItem(ClIcons.Close, if (sent.size == 1) "Remove embed" else "Remove embed: ${x.embed.site ?: x.embed.host}", careful = true, onClick = after { remove(x.embed.url) })
        }
        onStyle?.let { SheetItem(CardStyleIcon, if (m.cardStyle != null) "Edit style" else "Add a style", onClick = after(it)) }
        // A sticker has no text to copy (its body is only the fallback); desktop offers "Add to My stickers" instead.
        val stk = remember(m.id, m.contentJson) { stickerOf(m) }
        if (stk != null) {
            val ctx = androidx.compose.ui.platform.LocalContext.current
            val sc = rememberCoroutineScope()
            val inMine = remember(stk.id) { runCatching { Core.engine.isMySticker(stk.id) }.getOrDefault(false) }
            if (inMine) SheetItem(StickerIcon, "In My stickers", onClick = {})
            else SheetItem(StickerIcon, "Add to My stickers", onClick = act {
                sc.launch {
                    val r = withContext(Dispatchers.IO) { Core.engine.saveToMyStickers(stk.source, stk.id, stk.serverId, stk.name) }
                    android.widget.Toast.makeText(ctx, r.message, android.widget.Toast.LENGTH_SHORT).show()
                }
            })
        } else if (!m.bodyText.isNullOrEmpty()) {
            SheetItem(ClIcons.Copy, "Copy Text", onClick = act(onCopy))
            SheetItem(ClIcons.FileText, "Select Text", onClick = after(onSelectText))
        }
        m.attachment?.takeIf { it.state != "uploading" }?.let { a ->
            SheetItem(ClIcons.Download, "Download", onClick = act(onDownload))
            if (a.kind is uniffi.cl_ffi.FileKindFfi.Image || a.kind is uniffi.cl_ffi.FileKindFfi.Gif) SheetItem(ClIcons.Image, "Copy image", onClick = act(onCopyImage))
        }
        m.klipy?.let { g ->
            val clip = androidx.compose.ui.platform.LocalClipboardManager.current
            SheetItem(ClIcons.Link, "Copy GIF link", onClick = act { clip.setText(androidx.compose.ui.text.AnnotatedString(g.media.url)) })
            val fav = remember(g.slug) { runCatching { Core.engine.isGifSaved(g.slug) }.getOrDefault(false) }
            SheetItem(ClIcons.Star, if (fav) "Remove from favorites" else "Favorite GIF", onClick = act { runCatching { Core.engine.setGifSaved(g, !fav) } })
        }
        onShowPlain?.let { SheetItem(CardStyleIcon, if (m.id in ShownPlain.ids) "Show style" else "Show plain", onClick = act(it)) }
        SheetItem(ClIcons.Copy, "Copy Message ID", onClick = act(onCopyId))
        m.authorUserId?.let { uid -> SheetItem(ClIcons.You, "View Profile", onClick = act { ProfileNav.open(uid) }) }
        // Discord import: no profile to open for an unclaimed author; the card says so (and is where a claim starts).
        onAboutImported?.let { SheetItem(ClIcons.You, "About this author", onClick = after(it)) }
        onRoles?.let { SheetItem(ClIcons.Shield, "Roles", onClick = after(it)) }
        // Desktop's Pin / Save group: Pin first, then Save.
        if (onPin != null && canToggleSave(m)) SheetItem(ClIcons.Pin, if (m.pinned) "Unpin" else "Pin", onClick = act(onPin))
        // Server save sits next to Pin (desktop: Save to server / Remove from server / "Saved (pinned)").
        if (canToggleSave(m)) when (serverSave) {
            ServerSave.Save -> SheetItem(ClIcons.Archive, "Save to server", onClick = act(onServerSave))
            ServerSave.Remove -> SheetItem(ClIcons.Archive, "Remove from server", onClick = act(onServerSave))
            ServerSave.Pinned -> SheetItem(ClIcons.Archive, "Saved (pinned): Unpin first", onClick = {})
            ServerSave.Hidden -> {}
        }
        if (canToggleSave(m) && !m.pinned) SheetItem(ClIcons.SaveFloppy, if (m.saved) "Remove from my saves" else "Save for me", onClick = act(onSave))
        if (onReport != null) SheetItem(ClIcons.Report, "Report Message", careful = true, onClick = after(onReport))
        if (canDelete) SheetItem(ClIcons.Delete, if (m.isMine) "Delete" else "Delete (moderator)", careful = true, onClick = after(onDelete))
    }
}

@Composable
private fun SheetItem(icon: chat.cipherline.nativeapp.design.ClIconData, label: String, careful: Boolean = false, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = Cl.Geometry.ActionItem.minHeight.dp).clickable(onClick = onClick).padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        ClIcon(icon, 20.dp, if (careful) Cl.Colors.flash else Cl.Colors.muted)
        ClText(label, Cl.Roles.actionItem, if (careful) ClTone.Careful else ClTone.Body)
    }
}

@Composable
fun ConfirmDialog(title: String, body: String, confirm: String, onConfirm: () -> Unit, onDismiss: () -> Unit, obscuredGuard: Boolean = false) {
    Dialog(onDismissRequest = onDismiss) {
        // security-3 L-14: confirmations that sign a device out of the account drop a tap that arrives under another app's overlay (tap-jacking).
        // Opt-in: an overlay app (a screen filter, a chat bubble) would otherwise make EVERY confirm dialog ignore taps.
        if (obscuredGuard) ObscuredTouchGuard()
        Column(Modifier.background(Cl.Colors.deep, RoundedCornerShape(Cl.Radii.xl.dp)).border(1.dp, Cl.Colors.border, RoundedCornerShape(Cl.Radii.xl.dp)).padding(Cl.Spacing.modalCard.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText(title, Cl.Roles.modalTitle)
            ClText(body, Cl.Roles.body, ClTone.Secondary)
            Spacer(Modifier.heightIn(min = 6.dp))
            // usertest3: dialog actions sit at the END (mobile convention: dismiss, then confirm).
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End)) {
                ClButton("Cancel", onDismiss, variant = ClButtonVariant.Ghost)
                ClButton(confirm, onConfirm, variant = ClButtonVariant.Danger)
            }
        }
    }
}


/**
 * A message still in the outbox. Desktop shows it as sent and flags it only once it is overdue; a phone
 * also says what it is waiting for, because it is routinely offline: "Sending…" while the link is up,
 * "Waiting for connection — sends when you're back online" when it is down, and after 10 s of an UP link
 * without a confirmation the same red "!" as desktop with Retry / Discard (the outbox keeps retrying either way).
 */
@Composable
private fun PendingCaption(m: MessageFfi, onRetry: () -> Unit, onDiscard: () -> Unit) {
    val conn by Core.connection.collectAsStateCompat()
    val offline = connectionIsOutage(conn)
    val bornMs = remember(m.id) { runCatching { java.time.Instant.parse(m.orderAt).toEpochMilli() }.getOrDefault(System.currentTimeMillis()) }
    var overdue by remember(m.id) { mutableStateOf(System.currentTimeMillis() - bornMs >= UNDELIVERED_AFTER_MS) }
    LaunchedEffect(m.id, overdue) { if (!overdue) { kotlinx.coroutines.delay((UNDELIVERED_AFTER_MS - (System.currentTimeMillis() - bornMs)).coerceAtLeast(0)); overdue = true } }
    Row(Modifier.padding(top = 3.dp).semantics(mergeDescendants = true) {}, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
        if (overdue && !offline) {
            UndeliveredDisc(onRetry, onDiscard, "Still sending — taking longer than usual", m.bodyText ?: m.attachment?.filename)
            ClText("Not delivered yet", Cl.Roles.caption, ClTone.Careful)
        } else {
            ClIcon(ClIcons.Clock, 11.dp, Cl.Colors.faint)
            ClText(if (offline) "Queued — waiting for connection" else "Sending…", Cl.Roles.caption, ClTone.Tertiary)
        }
    }
}

/** Why the server refused a failed send, in plain words (core keeps it with the message). */
@Composable
private fun failureReason(id: String): String {
    val r by produceState<String?>(null, id) { value = withContext(Dispatchers.IO) { runCatching { Core.engine.sendFailureReason(id) }.getOrNull() } }
    return r ?: "Couldn’t send"
}

/** Desktop's `UndeliveredIndicator`: a 16 px flash disc with "!" after the text; tap opens
 *  "Message not delivered" with Retry and Discard. On a phone that is a bottom sheet (calls-polish
 *  #4: desktop's anchored popover covered the very message it was about, worse at 1.3× font): the
 *  sheet quotes the message on top, so what you are retrying or discarding stays in view. */
@Composable
internal fun UndeliveredDisc(onRetry: () -> Unit, onDiscard: () -> Unit, reason: String? = null, preview: String? = null, copyText: String? = null, initiallyOpen: Boolean = false) {
    var open by remember { mutableStateOf(initiallyOpen) }
    val clip = LocalClipboardManager.current
    Box(Modifier.padding(start = 8.dp, bottom = 2.dp)) {
        // 48 dp target around the 16 px disc (desktop size), so it is easy to hit.
        Box(
            Modifier.size(32.dp).clip(CircleShape)
                .semantics { contentDescription = "Message not delivered"; role = Role.Button }
                .clickable { open = true },
            contentAlignment = Alignment.Center,
        ) {
            Box(Modifier.size(16.dp).background(Cl.Colors.flash, CircleShape), contentAlignment = Alignment.Center) {
                ClText("!", TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(900), fontSize = 11.sp, lineHeight = 11.sp), color = Cl.Colors.onFlash)
            }
        }
    }
    chat.cipherline.nativeapp.design.ClSheetIf(open, { open = false }) { closer ->
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 16.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            if (!preview.isNullOrBlank()) Row(
                Modifier.fillMaxWidth().background(Cl.Colors.surface, RoundedCornerShape(14.dp)).padding(12.dp),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    ClText("You", Cl.Roles.previewAuthor, ClTone.Secondary)
                    ClText(preview, Cl.Roles.previewBody, maxLines = 3)
                }
                Box(Modifier.size(16.dp).background(Cl.Colors.flash, CircleShape), contentAlignment = Alignment.Center) {
                    ClText("!", TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(900), fontSize = 11.sp, lineHeight = 11.sp), color = Cl.Colors.onFlash)
                }
            }
            ClText("Message not delivered", Cl.Roles.sectionLabel, ClTone.Careful, uppercase = true, modifier = Modifier.padding(start = 8.dp, top = 6.dp))
            reason?.let { ClText(it, Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(start = 8.dp, bottom = 4.dp)) }
            SheetItem(ClIcons.Refresh, "Retry", onClick = closer.click(onRetry))
            SheetItem(ClIcons.Delete, "Discard", careful = true, onClick = closer.click(onDiscard))
            // CHAT-026 (desktop undeliveredSend.ts: the menu is Retry / Discard / Copy Text): the draft text is never lost.
            if (!copyText.isNullOrEmpty()) SheetItem(ClIcons.Copy, "Copy Text", onClick = closer.click { clip.setText(AnnotatedString(copyText)) })
        }
    }
}

/** A shareable content:// URI for decrypted bytes (Copy image). Lives in cache/shared, cleared on start. */
fun shareUri(context: android.content.Context, filename: String, bytes: ByteArray): android.net.Uri {
    // L-10: an unguessable folder per copy (cache/shared/out/<uuid>/), swept on return / background (SharedCache) and at every start.
    val f = SharedCache.newFile(context, filename).apply { writeBytes(bytes) }
    return androidx.core.content.FileProvider.getUriForFile(context, "${context.packageName}.files", f)
}

/** Deletes every decrypted share-out copy (app start). One mechanism: [SharedCache] (which also sweeps on foreground / background). */
fun purgeShared(context: android.content.Context) = SharedCache.sweep(context, 0)

fun safeName(name: String): String = name.replace(Regex("[^A-Za-z0-9._ -]"), "_").take(120).ifBlank { "file" }


/** "Ada is typing…" above the composer, with the hopping dots (desktop ChatPane). */
@Composable
private fun TypingLine(conversationId: String) {
    var label by remember(conversationId) { mutableStateOf<String?>(null) }
    LaunchedEffect(conversationId) { label = withContext(Dispatchers.IO) { Core.engine.typingLabel(conversationId) } }
    LaunchedEffect(conversationId) {
        Core.events.collect { e ->
            if (e is uniffi.cl_ffi.EngineEventFfi.Typing && e.conversationId == conversationId) label = withContext(Dispatchers.IO) { Core.engine.typingLabel(conversationId) }
            if (e is uniffi.cl_ffi.EngineEventFfi.MessagesChanged && conversationId in e.conversationIds) label = withContext(Dispatchers.IO) { Core.engine.typingLabel(conversationId) }
        }
    }
    androidx.compose.animation.AnimatedVisibility(label != null) {
        Row(
            Modifier.fillMaxWidth().padding(start = 18.dp, end = 18.dp, top = 2.dp, bottom = 2.dp)
                .semantics { liveRegion = androidx.compose.ui.semantics.LiveRegionMode.Polite },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ClTypingDots(Cl.Colors.lume, dot = 5.dp, gap = 3.dp)
            ClText(label ?: "", Cl.Roles.caption, ClTone.Secondary, maxLines = 1)
        }
    }
}


/** The message as display text (mention tokens as `@Name`), for screen readers and copies. */
fun displayText(text: String): String = uniffi.cl_ffi.textSegments(text, null).joinToString("") { seg ->
    when (seg) {
        is uniffi.cl_ffi.TextSegmentFfi.Text -> seg.text
        is uniffi.cl_ffi.TextSegmentFfi.UserMention -> "@" + seg.label
        is uniffi.cl_ffi.TextSegmentFfi.RoleMention -> "@" + seg.label
        is uniffi.cl_ffi.TextSegmentFfi.Emoji -> ":" + seg.name + ":"
    }
}

/** Message text with desktop's mention pills (`.mention`: lume 12 % wash, lume, 700) — and desktop's formatting
 *  (FormattedText.kt): a formatted message draws as blocks, each text run through the same leaf renderer as before. */
@Composable
private fun MessageText(text: String, style: TextStyle, modifier: Modifier = Modifier, contentJson: String? = null, truncated: Boolean = false) {
    val me = remember { Core.me }
    val serverId = LocalEmojiServerId.current
    val context = androidx.compose.ui.platform.LocalContext.current
    val roleColors = LocalChannelColors.current.role
    PersonalEmojis.ensureWired()
    // Re-resolved when the channel list or emoji lists change (links show the CURRENT channel name).
    // perf-1: only a text that can hold an emoji / channel / shortcode token reads (and so recomposes on) the emoji-list version; see dependsOnEmojiLists.
    val v = if (RowFacts.needsListVersion(serverId, contentJson)) PersonalEmojis.version.intValue else 0   // scroll-perf: was `dependsOnEmojiLists(text)`; see RowFacts.needsListVersion
    val fmt = remember(text, truncated) { FormattedCache.get(text, truncated) }
    val msgStyle = remember(contentJson) { contentJson?.let { runCatching { RowFacts.messageStyle(it) }.getOrNull() } }
    val density = androidx.compose.ui.platform.LocalDensity.current
    // Inside a message card (MessageCard.kt): the card's text colour, alignment, spacing and glow (desktop: the card element).
    val ink = LocalCardInk.current
    if (!fmt.plain) {
        FormattedMessage(
            fmt, withCardInk(withMessageStyle(style, msgStyle), ink), style.fontSize.value, modifier,
            segsFor = { t -> ChatSegmentCache.get(t, me, serverId, contentJson, v) },
            leaf = { segs -> appendChatSegments(segs, context, roleColors, ink?.color) },
            inlineFor = { segs, st -> emojiInline(segs, 1.375f, st, density, serverId) },
            pills = { a, l -> Modifier.drawBehind { drawPills(a, l()) } },
        )
        return
    }
    // Escapes are already resolved in the plain text (`2 \* 3` shows `2 * 3`).
    @Suppress("NAME_SHADOWING") val text = fmt.plainText
    val segs = remember(text, me, serverId, contentJson, v) { ChatSegmentCache.get(text, me, serverId, contentJson, v) }
    // Desktop's jumbo rule: an emoji-only message (native and/or custom) draws them bigger; the
    // style's font size is already scaled, custom images are exactly 1em there, 1.375em inline.
    val jumbo = remember(text) { RowFacts.jumbo(text) > 1f }
    // The whole-message font / size (desktop messageFont / messageSize); emoji-only "jumbo" ignores the size.
    @Suppress("NAME_SHADOWING") val style = withCardInk(if (jumbo) withMessageStyle(style, msgStyle?.let { it.copy(size = null, scale = 1f) }) else withMessageStyle(style, msgStyle), ink)
    val em = if (jumbo) 1.0f else 1.375f
    val inkColor = ink?.color
    val annotated = remember(segs, jumbo, roleColors, inkColor, chat.cipherline.nativeapp.design.A11y.prefs.underlineLinks, chat.cipherline.nativeapp.design.ClTheme.palette) {   // palette: a theme switch rebuilds the spans
        androidx.compose.ui.text.buildAnnotatedString {
            appendChatSegments(segs, context, roleColors, inkColor)
            // T9: native emoji inside text draw at 1.25em (desktop renderTextWithEmoji); a jumbo
            // (emoji-only) message is already scaled as a whole.
            if (!jumbo) {
                val built = toAnnotatedString().text
                for (r in RowFacts.emojiSpans(built)) {
                    addStyle(androidx.compose.ui.text.SpanStyle(fontSize = 1.25.em), r.start.toInt(), r.end.toInt())
                }
            }
        }
    }
    val inline = remember(segs, em, style) { emojiInline(segs, em, style, density, serverId) }
    var layout by remember { mutableStateOf<androidx.compose.ui.text.TextLayoutResult?>(null) }
    androidx.compose.material3.Text(
        annotated, modifier.drawBehind { drawPills(annotated, layout) }, color = inkColor ?: Cl.Colors.text.copy(alpha = 0.9f), style = style,
        inlineContent = inline, onTextLayout = { layout = it },
    )
}

/** Mentions, custom emoji, `#channel` pills and linkified URLs for one run of message text (desktop renderTextWithMentions). */
internal fun androidx.compose.ui.text.AnnotatedString.Builder.appendChatSegments(segs: List<uniffi.cl_ffi.ChatSegmentFfi>, context: android.content.Context, roleColors: Map<String, String>, ink: Color? = null) {
    // Inside a card with its own text colour, links and mentions take that colour (desktop message-card.css, data-card-fg).
    if (ink != null) {
        for (seg in segs) when (seg) {
            is uniffi.cl_ffi.ChatSegmentFfi.Text -> appendWithLinks(seg.text, ink) { openLink(context, it) }
            is uniffi.cl_ffi.ChatSegmentFfi.UserMention -> {
                val uid = seg.userId
                val pill: androidx.compose.ui.text.AnnotatedString.Builder.() -> Unit = {
                    withStyle(androidx.compose.ui.text.SpanStyle(color = ink, fontWeight = androidx.compose.ui.text.font.FontWeight.Bold, background = ink.copy(alpha = 0.16f))) { append("\u2009@" + seg.label + "\u2009") }
                }
                if (uid != null && Core.engine.userKnown(uid)) withLink(androidx.compose.ui.text.LinkAnnotation.Clickable("mention:$uid", PressedUnderline) { ProfileNav.open(uid) }) { pill() } else pill()
            }
            is uniffi.cl_ffi.ChatSegmentFfi.RoleMention -> withStyle(androidx.compose.ui.text.SpanStyle(color = ink, fontWeight = androidx.compose.ui.text.font.FontWeight.Bold, background = ink.copy(alpha = 0.16f))) { append("\u2009@" + seg.label + "\u2009") }
            else -> appendChatSegments(listOf(seg), context, roleColors, null)
        }
        return
    }
    for (seg in segs) {
        when (seg) {
            is uniffi.cl_ffi.ChatSegmentFfi.Text -> appendWithLinks(seg.text) { openLink(context, it) }
            // Tap a mention to open that person's profile (desktop handleMentionClick).
            is uniffi.cl_ffi.ChatSegmentFfi.UserMention -> {
                val uid = seg.userId
                // @everyone / @here: a stronger pill, not clickable. Your own mention: amber.
                if (uid == null) pill("@" + seg.label, Cl.Colors.lume, 0.20f)
                // M-01: tappable only when the id is a person this device knows (desktop isUserKnown).
                else if (!Core.engine.userKnown(uid)) { if (seg.me) pill("@" + seg.label, Cl.Colors.glow, 0.25f) else pill("@" + seg.label) }
                else if (seg.me) withLink(androidx.compose.ui.text.LinkAnnotation.Clickable("mention:$uid", PressedUnderline) { ProfileNav.open(uid) }) { pill("@" + seg.label, Cl.Colors.glow, 0.25f) }
                else withLink(androidx.compose.ui.text.LinkAnnotation.Clickable("mention:$uid", PressedUnderline) { ProfileNav.open(uid) }) { pill("@" + seg.label) }
            }
            is uniffi.cl_ffi.ChatSegmentFfi.RoleMention -> { val c = parseHexColor(roleColors[seg.roleId]); if (c != null) pill("@" + seg.label, c, 0.20f, ink = chat.cipherline.nativeapp.design.readableNameColor(c) ?: c) else pill("@" + seg.label) }
            // Custom emoji draw inline as their image (personal or the channel's server emoji);
            // the alternate text keeps `:name:` for copy and accessibility.
            is uniffi.cl_ffi.ChatSegmentFfi.Emoji -> appendInlineContent("ce|${seg.name}|${seg.id}", ":" + seg.name + ":")
            // Desktop ChannelRefPill: a tappable link to a channel you can see, else inert.
            is uniffi.cl_ffi.ChatSegmentFfi.ChannelRef -> {
                val label = (if (seg.kind == "call") "\uD83D\uDD0A " else "#") + seg.label
                val cid = seg.channelId
                if (cid != null) withLink(androidx.compose.ui.text.LinkAnnotation.Clickable("channel:$cid", PressedUnderline) { ChannelNav.open(cid) }) { channelPill(label, true) }
                // Inert (private, deleted, another server): desktop shows its tooltip on hover; a tap
                // shows the same words here, and never navigates.
                else withLink(androidx.compose.ui.text.LinkAnnotation.Clickable("channel-inert") { android.widget.Toast.makeText(context, "You can’t view this channel, or it no longer exists", android.widget.Toast.LENGTH_SHORT).show() }) { channelPill(label, false) }
            }
        }
    }
}

/** The inline images for the custom emoji in [segs] (keys `ce|name|id`, as [appendChatSegments] writes them). */
internal fun emojiInline(segs: List<uniffi.cl_ffi.ChatSegmentFfi>, em: Float, style: TextStyle, density: androidx.compose.ui.unit.Density, serverId: String?): Map<String, androidx.compose.foundation.text.InlineTextContent> =
    segs.filterIsInstance<uniffi.cl_ffi.ChatSegmentFfi.Emoji>().associate { seg ->
        val (name, id) = seg.name to seg.id
        val px = with(density) { (style.fontSize.value * em).sp.toDp() }
        "ce|$name|$id" to androidx.compose.foundation.text.InlineTextContent(
            androidx.compose.ui.text.Placeholder(em.em, em.em, androidx.compose.ui.text.PlaceholderVerticalAlign.TextCenter),
        ) {
            if (id.startsWith("p_")) PersonalEmojiImage(id, name, px, Modifier.fillMaxSize())
            else ServerEmojiImage(serverId, id, name, px, Modifier.fillMaxSize(), saveable = true)
        }
    }

/**
 * Desktop `ChannelRefPill` (a link you can open: text colour on a white wash; inert: faint, fainter
 * wash). ux-polish: desktop's white/7 wash alone was 1.17:1 against the row — the owner couldn't see
 * the chip on his phone — so on mobile the chip also gets a drawn rounded frame (white 45 %, ≥ 4.2:1
 * against every row background) and a slightly stronger wash; text stays ≥ 9:1. See [drawPills].
 */
private fun androidx.compose.ui.text.AnnotatedString.Builder.channelPill(label: String, link: Boolean) {
    val start = length
    withStyle(androidx.compose.ui.text.SpanStyle(
        color = if (link) Cl.Colors.text else Cl.Colors.muted,
        fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold,
    )) { append("\u2009" + label + "\u2009") }
    addStringAnnotation(PILL_TAG, pillSpec(Cl.Colors.bright.copy(alpha = if (link) 0.14f else 0.06f), if (link) Cl.Colors.bright.copy(alpha = 0.45f) else null), start, length)
}

/**
 * Desktop renderTextWithLinks: each `https?://` link in lume, tappable, opened through the
 * validated external open (http(s) only). Tapping a link never toggles the row's save.
 */
private fun androidx.compose.ui.text.AnnotatedString.Builder.appendWithLinks(text: String, ink: Color? = null, open: (String) -> Unit) {
    var at = 0
    for (l in RowFacts.findLinks(text)) {
        val s = l.start.toInt(); val e = l.end.toInt()
        if (s < at || e > text.length) continue
        append(text.substring(at, s))
        withLink(androidx.compose.ui.text.LinkAnnotation.Clickable(
            l.url,
            // Accessibility → Underline links: always underlined, not only coloured.
            androidx.compose.ui.text.TextLinkStyles(if (ink != null) androidx.compose.ui.text.SpanStyle(color = ink, textDecoration = androidx.compose.ui.text.style.TextDecoration.Underline) else androidx.compose.ui.text.SpanStyle(color = chat.cipherline.nativeapp.design.readableText(Cl.Colors.lume), textDecoration = if (chat.cipherline.nativeapp.design.A11y.prefs.underlineLinks) androidx.compose.ui.text.style.TextDecoration.Underline else null)),
        ) { open(l.url) }) { append(LinkGuard.stripHidden(text.substring(s, e))) }   // L-9: no bidi overrides / zero-width characters in a link's visible text
        at = e
    }
    append(text.substring(at))
}

private fun androidx.compose.ui.text.AnnotatedString.Builder.pill(
    label: String, tint: Color = Cl.Colors.lume, wash: Float = 0.16f,
    // Desktop ChatPane pills: accent / own-mention pills draw in the theme's own `-text` token (`text-cl-lume-text`,
    // `text-cl-glow-text`), a role pill in `readableNameColor(roleColor)`. The extra phone-only lift toward white until
    // 4.5:1 is GONE (owner 2026-11-26: no automatic contrast adjustments of anyone's colours): a role colour is shown as
    // desktop shows it, and a custom theme's accent exactly as picked.
    ink: Color = chat.cipherline.nativeapp.design.readableText(tint),
) {
    // The chip gets a drawn frame in the tint (the wash alone was faint). See [drawPills].
    val start = length
    withStyle(androidx.compose.ui.text.SpanStyle(color = ink, fontWeight = androidx.compose.ui.text.font.FontWeight.Bold)) {
        // Thin spaces stand in for the pill's 6 px side padding.
        append("\u2009" + label + "\u2009")
    }
    addStringAnnotation(PILL_TAG, pillSpec(tint.copy(alpha = wash), tint.copy(alpha = 0.55f)), start, length)
}

internal const val PILL_TAG = "clpill"
/** Desktop's hover underline, as the pressed state of a mention / channel chip. */
private val PressedUnderline = androidx.compose.ui.text.TextLinkStyles(pressedStyle = androidx.compose.ui.text.SpanStyle(textDecoration = androidx.compose.ui.text.style.TextDecoration.Underline))
private fun pillSpec(fill: Color, border: Color?) = "${fill.toArgb()}|${border?.toArgb() ?: 0}"

/**
 * Draws the mention / channel chips marked with [PILL_TAG]: a rounded wash plus a 1 dp frame, per
 * line when a chip wraps. Drawn behind the text (SpanStyle backgrounds can't round or frame).
 */
private fun androidx.compose.ui.graphics.drawscope.DrawScope.drawPills(text: androidx.compose.ui.text.AnnotatedString, layout: androidx.compose.ui.text.TextLayoutResult?) {
    layout ?: return
    // The laid-out text is the same characters (Text restyles links, so compare the string only).
    if (layout.layoutInput.text.text != text.text) return
    val r = androidx.compose.ui.geometry.CornerRadius(4.dp.toPx())
    val stroke = androidx.compose.ui.graphics.drawscope.Stroke(1.dp.toPx())
    val padY = 1.dp.toPx()
    for (a in text.getStringAnnotations(PILL_TAG, 0, text.length)) {
        val (fill, border) = a.item.split('|').map { Color(it.toInt()) }
        val end = a.end.coerceAtMost(layout.layoutInput.text.length)
        if (a.start >= end) continue
        val firstLine = layout.getLineForOffset(a.start); val lastLine = layout.getLineForOffset(end - 1)
        for (line in firstLine..lastLine) {
            val s0 = maxOf(a.start, layout.getLineStart(line)); val e0 = minOf(end, layout.getLineEnd(line, visibleEnd = true))
            if (s0 >= e0) continue
            val left = layout.getHorizontalPosition(s0, usePrimaryDirection = true)
            val right = layout.getHorizontalPosition(e0, usePrimaryDirection = true)
            val top = layout.getLineTop(line) + padY; val bottom = layout.getLineBottom(line) - padY
            val tl = androidx.compose.ui.geometry.Offset(minOf(left, right), top)
            val sz = androidx.compose.ui.geometry.Size(kotlin.math.abs(right - left), bottom - top)
            drawRoundRect(fill, tl, sz, r)
            if (border.alpha > 0f) drawRoundRect(border, tl + androidx.compose.ui.geometry.Offset(stroke.width / 2, stroke.width / 2), androidx.compose.ui.geometry.Size(sz.width - stroke.width, sz.height - stroke.width), r, style = stroke)
        }
    }
}

/**
 * T16 (desktop: drag-select any part of a message). Touch can't drag-select inside a row whose
 * long-press opens the menu, so "Select Text" shows the text here, selectable like any text.
 */
@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun SelectTextSheet(text: String, onDismiss: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onDismiss)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onDismiss: () -> Unit = { sheet.close() }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            ClText("Select Text", Cl.Roles.sectionLabel, ClTone.Tertiary, uppercase = true)
            androidx.compose.foundation.text.selection.SelectionContainer {
                androidx.compose.material3.Text(text, color = Cl.Colors.text, style = Cl.Roles.body)
            }
        }
    }
}


/**
 * Reaction pills that animate: [initial] are the ones already there when the row came on screen
 * (no pop when scrolling back to a message); removed ones linger, shrinking, at their old place.
 */
private class ReactionMotion(val initial: Set<String>) {
    private var prev: List<uniffi.cl_ffi.ReactionFfi> = emptyList()
    private val ghosts = androidx.compose.runtime.mutableStateMapOf<String, Pair<Int, uniffi.cl_ffi.ReactionFfi>>()

    fun merged(now: List<uniffi.cl_ffi.ReactionFfi>): List<Pair<uniffi.cl_ffi.ReactionFfi, Boolean>> {
        if (prev !== now) {
            prev.forEachIndexed { i, p -> if (now.none { it.emoji == p.emoji }) ghosts[p.emoji] = i to p }
            now.forEach { ghosts.remove(it.emoji) }
            prev = now
        }
        val out = now.map { it to false }.toMutableList()
        ghosts.values.sortedBy { it.first }.forEach { (i, r) -> out.add(i.coerceIn(0, out.size), r to true) }
        return out
    }

    @Composable
    fun Leaving(emoji: String, content: @Composable () -> Unit) {
        val reduce = chat.cipherline.nativeapp.design.LocalReduceMotion.current
        val vis = remember { androidx.compose.animation.core.MutableTransitionState(true).apply { targetState = false } }
        androidx.compose.animation.AnimatedVisibility(
            vis,
            exit = if (reduce) androidx.compose.animation.ExitTransition.None
                else androidx.compose.animation.scaleOut(androidx.compose.animation.core.tween(Cl.Timings.menuOut.toInt()), targetScale = 0.6f) +
                    androidx.compose.animation.fadeOut(androidx.compose.animation.core.tween(Cl.Timings.menuOut.toInt())),
        ) { content() }
        if (vis.isIdle && !vis.currentState) LaunchedEffect(Unit) { ghosts.remove(emoji) }
    }
}

@Composable
private fun rememberReactionMotion(id: String, now: List<uniffi.cl_ffi.ReactionFfi>) =
    remember(id) { ReactionMotion(now.map { it.emoji }.toSet()) }


/** In-memory state for the composer's playful touches (desktop ChatPane refs): empty-send crash, write-then-erase, paperclip shrug, hour chime. */
internal class ComposerEggs {
    var flash by mutableStateOf<String?>(null); private set
    var flashSeq by mutableIntStateOf(0); private set
    var chime by mutableIntStateOf(0); private set
    private var emptySends = 0
    private var emptyPool = 0
    private var highWater = 0
    private var erases = 0
    private var removals = 0
    var crashSeq by mutableIntStateOf(0); private set
    var shrugSeq by mutableIntStateOf(0); private set
    private var chimeSeq = 0

    private fun flashLine(l: String) { flash = l; flashSeq++ }
    fun clearFlash() { flash = null }
    private fun pool(n: String) = uniffi.cl_ffi.eggPool(n)

    /** A tap on the greyed-out Send with nothing to send: the 3rd one crashes the plane and speaks. */
    fun emptySend() {
        if (++emptySends >= 3) {
            emptySends = 0
            Eggs.found("plane-crash")
            crashSeq++
            val p = pool("empty_send"); flashLine(p[emptyPool++ % p.size])
        }
    }
    /** The field changed by typing: write 10+ characters and erase them all, three times. */
    fun typedTo(text: String) {
        if (text.isEmpty()) {
            if (highWater >= 10) {
                erases++
                if (erases >= 3) { Eggs.found("draft-erased"); val p = pool("draft_erased"); flashLine(p[(erases - 3) % p.size]) }
            }
            highWater = 0
        } else if (text.length > highWater) highWater = text.length
    }
    fun removedStaged() { if (++removals == 3) { Eggs.found("paperclip-shrug"); shrugSeq++ } }
    /** A real send: the counters of write-then-erase / unattach / empty-send start over. */
    fun sent() { highWater = 0; erases = 0; removals = 0; emptySends = 0 }
    /** After a new send: the hour chime (once per hour, in the :00 minute) and its line. */
    fun afterSend() {
        val now = System.currentTimeMillis()
        val cal = java.util.Calendar.getInstance()
        if (cal.get(java.util.Calendar.MINUTE) == 0 && runCatching { Core.engine.eggClaim("composer:on-the-hour", now, null, 50L * 60_000L) }.getOrDefault(false)) {
            Eggs.found("on-the-hour")
            chime = ++chimeSeq
            val p = pool("on_the_hour"); flashLine(p[cal.get(java.util.Calendar.HOUR_OF_DAY) % p.size])
            return
        }
        // CHAT-106 (desktop runSendTouches): the day's first send is claimed every day (a miss cannot re-roll), 1 in 8 gets a line;
        // then at most one very rare line a session. Structural only: the clock and dice, never the message.
        val day = cal.get(java.util.Calendar.YEAR) * 10000 + (cal.get(java.util.Calendar.MONTH) + 1) * 100 + cal.get(java.util.Calendar.DAY_OF_MONTH)
        val first = runCatching { Core.engine.eggClaim("composer:first-send-day:$day", now, null, null) }.getOrDefault(false)
        if (first && Math.random() < DelightPools.FIRST_TODAY_CHANCE) {
            chime = ++chimeSeq   // desktop composerRipple: the day's first send gets the rings too
            val pool = DelightPools.firstTodayPool(cal.get(java.util.Calendar.HOUR_OF_DAY)); flashLine(pool[(Math.random() * pool.size).toInt().coerceAtMost(pool.size - 1)]); return
        }
        if (!rareFired && Math.random() < 1.0 / 900) { rareFired = true; chime = ++chimeSeq; return }   // RARE_SEND_CHIME_CHANCE: amber rings, no line
        if (!rareFired && Math.random() < DelightPools.RARE_SEND_LINE_CHANCE) {
            rareFired = true
            val pool = DelightPools.RARE_SEND_LINES; flashLine(pool[(Math.random() * pool.size).toInt().coerceAtMost(pool.size - 1)])
        }
    }
    private var rareFired = false
    private var arrowSeq = 0
    /** CHAT-106: Up with nothing to edit. */
    fun arrowUpNothing() { val p = DelightPools.ARROW_UP_NOTHING_LINES; flashLine(p[arrowSeq++ % p.size]) }
    class Crash(val x: Float, val y: Float, val rot: Float, val alpha: Float)
    /** desktop `icocrash` .85 s ease-in: tumbles right and down, fades out, then pops back. Read in the layer block (draw phase). */
    fun crash(k: Float): Crash {
        if (k >= 1f) return Crash(0f, 0f, 0f, 1f)
        fun l(a: Float, b: Float, t0: Float, t1: Float) = a + (b - a) * ((k - t0) / (t1 - t0)).coerceIn(0f, 1f)
        return when {
            k < .2f -> Crash(l(0f, 3f, 0f, .2f), l(0f, -3f, 0f, .2f), l(0f, -8f, 0f, .2f), 1f)
            k < .45f -> Crash(l(3f, 5f, .2f, .45f), l(-3f, 2f, .2f, .45f), l(-8f, 40f, .2f, .45f), 1f)
            k < .75f -> Crash(l(5f, 3f, .45f, .75f), l(2f, 12f, .45f, .75f), l(40f, 110f, .45f, .75f), 1f)
            k < .88f -> Crash(l(3f, 2f, .75f, .88f), l(12f, 17f, .75f, .88f), l(110f, 125f, .75f, .88f), l(1f, 0f, .75f, .88f))
            k < .96f -> Crash(0f, 0f, 0f, 0f)
            else -> Crash(0f, 0f, 0f, l(0f, 1f, .96f, 1f))
        }
    }
    /** desktop `.cmp-shrug`: the paperclip rocks -16 / 14 / -6 degrees over ~0.7 s. */
    fun shrugDeg(k: Float): Float {
        if (k >= 1f) return 0f
        val kf = listOf(0f to 0f, .2f to -16f, .55f to 14f, .8f to -6f, 1f to 0f)
        for (i in 0 until kf.size - 1) if (k <= kf[i + 1].first) return kf[i].second + (kf[i + 1].second - kf[i].second) * ((k - kf[i].first) / (kf[i + 1].first - kf[i].first))
        return 0f
    }
}

/** The hour chime: three rings spreading off the Send button (desktop `SendChime`, 1.3 s). */
@Composable
private fun SendChime(key: Int) {
    val p = remember(key) { androidx.compose.animation.core.Animatable(0f) }
    LaunchedEffect(key) { p.animateTo(1f, androidx.compose.animation.core.tween(1300)) }
    androidx.compose.foundation.Canvas(Modifier.size(44.dp)) {
        for (i in 0..2) {
            val k = ((p.value * 1.4f) - i * .22f).coerceIn(0f, 1f)
            if (k > 0f && k < 1f) drawCircle(Cl.Colors.lume.copy(alpha = (1f - k) * .7f), radius = (22.dp.toPx()) * (1f + k * 1.6f), style = androidx.compose.ui.graphics.drawscope.Stroke(2.dp.toPx()))
        }
    }
}


/**
 * `chatSegments` parses text (links, mentions, emoji) in the core; a bubble that scrolls back into view recomposes and used to call
 * it again on the UI thread (307 calls in one short tour). The result only depends on the arguments and the emoji/channel
 * `version`, so a small LRU keeps it; a new version simply misses.
 */
internal object ChatSegmentCache {
    private data class Key(val text: String, val me: String?, val serverId: String?, val contentJson: String?, val v: Int)
    private val lru = object : LinkedHashMap<Key, List<uniffi.cl_ffi.ChatSegmentFfi>>(256, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Key, List<uniffi.cl_ffi.ChatSegmentFfi>>?) = size > 1200   // scroll-perf: 600 -> 1200 (the warm-up fills a window ahead of the viewport)
    }
    fun get(text: String, me: String?, serverId: String?, contentJson: String?, v: Int): List<uniffi.cl_ffi.ChatSegmentFfi> {
        val k = Key(text, me, serverId, contentJson, v)
        synchronized(lru) { lru[k]?.let { return it } }
        val t0 = if (ScrollPerf.on && android.os.Looper.myLooper() === android.os.Looper.getMainLooper()) System.nanoTime() else 0L
        val out = Core.engine.chatSegments(text, me, serverId, contentJson)
        if (t0 != 0L) ScrollPerf.record("miss.main.segs", (System.nanoTime() - t0) / 1000)
        synchronized(lru) { lru[k] = out }
        return out
    }
}

/**
 * While an info page only waits pre-composed (design/PageStack.kt warm layer) it must not re-load its storage stats / shared media on every
 * incoming message: it keeps the version it last showed and catches up the moment it is opened ([live]). Called inside the page's own
 * content (smooth-android), so [live] flipping recomposes that page only, never the thread under it.
 */
@Composable
private fun rememberShownVersion(live: Boolean, version: Int): Int {
    val shown = remember { intArrayOf(0) }
    SideEffect { if (live) shown[0] = version }
    return if (live) version else shown[0]
}
