package chat.cipherline.nativeapp.calls

import chat.cipherline.nativeapp.ui.rememberIo
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.ClDark as Cl   // app themes: the call stage is a dark island (spec §4)
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIconButton
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.LocalReduceMotion
import io.livekit.android.renderer.TextureViewRenderer
import kotlinx.coroutines.launch
import io.livekit.android.room.track.VideoTrack
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.VoiceMemberFfi

private val TileName = TextStyle(fontFamily = Cl.Fonts.nunito, fontWeight = FontWeight(700), fontSize = 13.sp, lineHeight = 17.sp)

/**
 * The in-call page, desktop look adapted to touch: the call name with the E2EE line and the
 * running timer on top, participant tiles (desktop ParticipantCard: round avatar in the speaking
 * ring, red mute / deafen badge, name pill; video tiles carry the name in a corner pill), tap a
 * tile to focus it (big tile + strip; tap again to return to the grid), and the desktop
 * ControlBar console at the bottom — one glass capsule: mic · deafen · speaker | camera (· flip)
 * | Leave. Wording follows desktop ControlBar.
 *
 * [canPublishVideo] mirrors the server entitlement for UX only (free tier is audio-only; the
 * LiveKit token is what actually enforces it).
 */
@Composable
fun CallScreen(
    call: CallRoom,
    title: String,
    canPublishVideo: Boolean,
    onLeave: () -> Unit,
    /** CALL-027: a PAID account whose channel lacks the VIDEO / SCREEN_SHARE bit (copy: desktop ControlBar's "don't have permission" titles). */
    cameraNoPerm: Boolean = false,
    shareNoPerm: Boolean = false,
    /** Screen share entitlement + channel bit; defaults to [canPublishVideo]. */
    canShare: Boolean = canPublishVideo,
    videoLockedCopy: String = "Video calling isn’t on your plan",
    /** Desktop ControlBar renders Deafen unconditionally — DM, group and server calls alike. */
    showDeafen: Boolean = true,
    onMinimize: (() -> Unit)? = null,
    /** Server calls: where the roster (deafen / server mute per person) comes from. */
    source: CallManager.Source? = null,
) {
    val tiles by call.tiles.collectAsState()
    val phase by call.phase.collectAsState()
    val shownPhase by call.phaseShown.collectAsState()   // conn-stability: the "Reconnecting…" label waits out a blip
    val mic by call.micOn.collectAsState()
    val cam by call.cameraOn.collectAsState()
    val speaker by call.speaker.collectAsState()
    val deaf by CallManager.deafened.collectAsState()
    val serverMuted by CallManager.serverMuted.collectAsState()
    val serverDeafened by CallManager.serverDeafened.collectAsState()
    val listenOnly by CallManager.listenOnly.collectAsState()
    // Moderator flags the API put on OUR participant metadata (desktop ControlBar serverMutedVideo / serverMutedScreenShare).
    val ownMeta by call.ownMeta.collectAsState()
    // Desktop ControlBar precedence: plan upsell (free) > moderator-disabled > no channel permission. The upsell is the
    // button's own action, so a free account never sees the other two (it could not use them anyway).
    val paidVideo = canPublishVideo || cameraNoPerm
    val paidShare = canShare || shareNoPerm
    val camBlocked = if (!paidVideo) null else if (ownMeta.serverMutedVideo) "Your camera has been disabled by a moderator" else if (cameraNoPerm) "You don't have permission to enable video in this channel" else null
    val shareBlocked = if (!paidShare) null else if (ownMeta.serverMutedScreenShare) "Screen sharing has been disabled by a moderator" else if (shareNoPerm) "You don't have permission to screen share in this channel" else null
    val since by call.connectedAtMs.collectAsState()
    val context = androidx.compose.ui.platform.LocalContext.current
    val remotes = tiles.filter { !it.isLocal }
    // usability2 #6 (desktop CallEncryptionIndicator 'connected'): the call is end-to-end encrypted
    // once THIS device holds the room key — the call never connects without one. Waiting for every
    // remote's first decrypted frame kept a big call on "Securing call…" for good: quiet people and
    // listeners send nothing to decrypt. Only a remote whose frames fail to decrypt changes the line.
    val secured = remotes.isNotEmpty() && call.hasKey() && remotes.none { it.e2ee == CallRoom.E2ee.Failed }
    val roster = rememberRoster(source)
    val server = rememberServerContext(source)
    // call-layouts: the stage decision lives in StageLayout; this is what the person chose (switch / tap / pin).
    val choice = remember(call) { StageChoice() }
    var pinned by rememberSaveable { mutableStateOf<String?>(null) }
    val stageMode = choice.plan?.mode
    var menuFor by remember { mutableStateOf<String?>(null) }
    var modFor by remember { mutableStateOf<VoiceMemberFfi?>(null) }
    // Desktop selfParticipantMenu: "Change Nickname" only when the server grants CHANGE_NICKNAME.
    val canNick by androidx.compose.runtime.produceState(false, server.ids?.first) {
        val sid = server.ids?.first ?: return@produceState
        value = runCatching { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.srvAccessRefresh(sid).canChangeOwnNickname } }.getOrDefault(false)
    }
    var shareQualityOpen by remember { mutableStateOf(false) }
    var cameraQualityOpen by remember { mutableStateOf(false) }
    var serverCallOpen by remember { mutableStateOf(false) }
    var nickFor by remember { mutableStateOf<String?>(null) }
    var reportUserFor by remember { mutableStateOf<Pair<String, String>?>(null) }
    var statsOpen by rememberSaveable { mutableStateOf(false) }
    var moreOpen by rememberSaveable { mutableStateOf(false) }
    var consoleOverflow by remember { mutableStateOf(false) }
    var shareMoved by remember { mutableStateOf(false) }
    var shareRequest by remember { mutableStateOf(0) }
    // call-audio: with a headset / Bluetooth around, the speaker control opens the route sheet;
    // with only earpiece + loudspeaker a tap simply toggles the loudspeaker.
    var routeOpen by remember { mutableStateOf(false) }
    val selectedRoute by call.audio.selected.collectAsState()
    val routes by call.audio.devices.collectAsState()
    fun routeOrToggle() {
        call.audio.refresh()
        val n = call.audio.devices.value.size
        when {
            n > 2 -> routeOpen = true
            // Only the loudspeaker (no earpiece / headset, e.g. a tablet or the emulator): turning it
            // "off" did nothing and said nothing (seen live) — say why instead.
            n <= 1 && speaker -> android.widget.Toast.makeText(context, "No earpiece or headset to switch to", android.widget.Toast.LENGTH_SHORT).show()
            else -> call.setSpeaker(!speaker)
        }
    }
    /** Fullscreen item key ("<id>|Camera" / "<id>|Share"). */
    var fullscreen by rememberSaveable { mutableStateOf<String?>(null) }
    var peopleOpen by rememberSaveable { mutableStateOf(false) }
    // Every picture as its own source (a sharer's camera AND share), shares first, your own camera last.
    val fsSources = remotes.filter { it.screen != null }.map { it.forItem(StageLayout.Kind.Share) } +
        remotes.filter { it.camera != null }.map { it.forItem(StageLayout.Kind.Camera) } +
        tiles.filter { it.isLocal && it.camera != null }.map { it.forItem(StageLayout.Kind.Camera) }
    fun fsKey(t: CallRoom.Tile) = StageLayout.key(t.identity, if (t.isShare) StageLayout.Kind.Share else StageLayout.Kind.Camera)
    if (fullscreen != null && fsSources.none { fsKey(it) == fullscreen }) fullscreen = null
    // calls-3 (#5): the tapped tile's current frame goes with it, so fullscreen shows a picture at once.
    var fsPeek by remember { mutableStateOf<Pair<String, androidx.compose.ui.graphics.ImageBitmap>?>(null) }
    if (pinned != null && tiles.none { it.identity == pinned }) { pinned = null }
    // Back: leave a chosen focus first (to the grid), then minimise.
    if (onMinimize != null) androidx.activity.compose.BackHandler(enabled = fullscreen == null) {
        if (choice.focusKey != null || choice.userMode != StageLayout.UserMode.Auto) { choice.focusKey = null; pinned = null; choice.userMode = StageLayout.UserMode.Auto } else onMinimize()
    }
    // Watching a share puts it on the stage (Auto focus); the newest watch leads when there are several.
    val watchingNow by call.watching.collectAsState()
    var watchedBefore by remember { mutableStateOf(emptySet<String>()) }
    LaunchedEffect(watchingNow) { (watchingNow - watchedBefore).lastOrNull()?.let { choice.lastWatched = it; choice.focusKey = null; if (choice.userMode == StageLayout.UserMode.Grid) choice.userMode = StageLayout.UserMode.Auto }; watchedBefore = watchingNow }
    // Keep the screen on while any video or share is visible in the call (your own camera too) — owner 2026-11-16.
    // A view-level flag: it only applies while this call page is in a visible window, so it ends by itself when the call is
    // minimised (this composable leaves), the app goes to the background or the screen is locked, and on leave. Audio-only
    // calls let the phone sleep (the earpiece proximity lock blanks the screen at the ear; the call keeps running).
    val keepAwakeView = androidx.compose.ui.platform.LocalView.current
    val anyVideo = tiles.any { it.camera != null || it.screen != null }
    // The window flag is set and cleared explicitly (a view-level keepScreenOn alone stayed on after a trip through PiP, seen
    // live); the window manager still honours it only while the window is visible, so background / lock / minimised all sleep.
    val keepAwakeWindow = remember(context) { context.findActivity()?.window }
    DisposableEffect(keepAwakeView, anyVideo) {
        if (anyVideo) keepAwakeWindow?.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        else keepAwakeWindow?.clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        chat.cipherline.nativeapp.core.ClLog.i("CallScreen", "keepScreenOn=$anyVideo")
        onDispose { keepAwakeWindow?.clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON); chat.cipherline.nativeapp.core.ClLog.i("CallScreen", "keepScreenOn=false (call page gone or video changed)") }
    }
    // App hidden (home, recents, screen off) and not in PiP: no remote video at all; audio continues.
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current
    DisposableEffect(lifecycle, call) {
        val obs = androidx.lifecycle.LifecycleEventObserver { _, e ->
            when (e) {
                androidx.lifecycle.Lifecycle.Event.ON_STOP -> call.setBackground(true)
                androidx.lifecycle.Lifecycle.Event.ON_START -> call.setBackground(false)
                else -> {}
            }
        }
        lifecycle.lifecycle.addObserver(obs)
        onDispose { lifecycle.lifecycle.removeObserver(obs); call.setBackground(false) }
    }
    // Leaving this page (minimised to the pill) receives no video: nothing is on screen to show it (PiP keeps its own item).
    // calls-ux-2 (B2): what was on screen keeps flowing at the low layer for a short grace (CallRoom.leavePage), so coming back is instant.
    DisposableEffect(call) { onDispose { call.leavePage() } }
    val speakDenied = server.speakDenied
    fun extras(t: CallRoom.Tile) = TileExtras(roster[t.identity], server.colors[t.identity], pinned == t.identity)
    CallAudioSheets() // CallAudio.kt: route / per-user volume sheets

    val renderers = remember(call) { RendererCache(call) }
    fun openFs(key: String) {
        fsPeek = fsSources.firstOrNull { fsKey(it) == key }?.video?.let { tr -> renderers.snapshot(tr) }?.let { key to it }
        if (CallRx.log) chat.cipherline.nativeapp.core.ClLog.i("CallRx", "fs_open $key peek=${fsPeek != null} t=${android.os.SystemClock.elapsedRealtime()}")
        fullscreen = key
    }
    DisposableEffect(renderers) { onDispose { renderers.releaseAll() } }
    // calls-ux-2 (B1): keep the renderer of EVERY live picture. Only `video` (share wins over camera) was kept, so a sharer's camera
    // tile lost its renderer on every roster change: released, rebuilt, first-frame watchdog, nudges — seen live as an avatar for ~13 s.
    LaunchedEffect(tiles) { renderers.retain(tiles.flatMap { listOfNotNull(it.video, it.camera, it.screen) }.toSet()) }
    androidx.compose.runtime.CompositionLocalProvider(LocalRendererCache provides renderers) {
    val inPip by Pip.inPip.collectAsState()
    // PiP shows only the call (PipOverlay): sheets close on the way in (no app chrome in the window); layout, focus, page and a
    // fullscreen item are kept, so coming back restores exactly what was there.
    LaunchedEffect(inPip) { if (inPip) { menuFor = null; moreOpen = false; statsOpen = false; peopleOpen = false; routeOpen = false; shareQualityOpen = false; modFor = null; nickFor = null; reportUserFor = null } }
    // PiP's camera action is offered only when the camera may really be turned on in this call.
    androidx.compose.runtime.SideEffect { Pip.cameraAllowed = paidVideo && camBlocked == null }
    @Composable fun Console(vertical: Boolean) {
        // The console (desktop ControlBar `.cl-console`): one glass capsule — bottom in portrait, a rail on the
        // right edge in landscape (the thumb side; it used to eat half the height of a landscape screen).
        BoxWithConstraints(if (vertical) Modifier.fillMaxHeight().padding(horizontal = 6.dp, vertical = 6.dp) else Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 12.dp), contentAlignment = Alignment.Center) {
            val room = if (vertical) maxHeight else maxWidth
            // calls-ux-2 (owner L11): the console is mic · audio (deafen; long-press = output route) | camera · share · ⋮ | leave.
            // The speaker button left (the route lives on the audio button), flip lives on your own picture (L4).
            val full = 5 + (if (showDeafen) 1 else 0)
            val tight = (room * 0.9f - 44.dp) / (full + 0.8f) < 48.dp
            consoleOverflow = tight
            var count = full // controls + More + Leave (≈1.8 wide)
            // usability2: the real width at 48 dp (capsule padding 12, two separators 7 + 13, 6 dp gaps).
            // A server call (Deafen) at 360 dp still did not fit and Leave was clipped: Share moves to More.
            val fits = { n: Int -> 12.dp + 48.dp * n + 20.dp + 6.dp * (n + 1) <= room }
            // calls-ux-2 (L11): the owner's bar is mic · audio · camera · share · ⋮ · leave. On a 360 dp phone that did not fit at
            // 48 dp, so Share fell into More; a compact console (46 dp, 4 dp gaps and padding) keeps all six. Only a still narrower
            // screen moves Share to More.
            val fitsCompact = { n: Int -> 8.dp + 46.dp * n + 20.dp + 4.dp * (n + 1) <= room }
            val compact = tight && !fits(count) && fitsCompact(count)
            val shareInMore = tight && !fits(count) && !compact
            shareMoved = shareInMore
            if (shareInMore) count -= 1
            val size = if (compact) 46.dp else ((room * 0.9f - 44.dp) / (count + 0.8f)).coerceIn(48.dp, if (vertical) 52.dp else 58.dp)
            val gap = if (compact) 4.dp else 6.dp
            val roomForLabel = !vertical && room > size * (count + 2.2f) + 60.dp
            val capsule = Modifier.clip(RoundedCornerShape(50)).background(Color.White.copy(alpha = 0.05f))
                .border(1.dp, Color.White.copy(alpha = 0.10f), RoundedCornerShape(50)).padding(if (compact) 4.dp else 6.dp)
            val buttons = @Composable {
                // call-audio: push-to-talk replaces the mic toggle (hold to transmit).
                // Egg (desktop mute-dizzy): five mic toggles in 2.5 s and the mic spins dizzy (desktop `icodizzy`, 0.8 s).
                val dizzy = remember { androidx.compose.animation.core.Animatable(0f) }
                androidx.compose.runtime.LaunchedEffect(chat.cipherline.nativeapp.ui.CallEggs.dizzySeq) {
                    if (chat.cipherline.nativeapp.ui.CallEggs.dizzySeq > 0) {
                        dizzy.snapTo(0f); dizzy.animateTo(380f, androidx.compose.animation.core.tween(440)); dizzy.animateTo(350f, androidx.compose.animation.core.tween(160)); dizzy.animateTo(360f, androidx.compose.animation.core.tween(200))
                    }
                }
                if (CallAudio.pttEnabled() && !listenOnly) PushToTalkButton(Modifier.size(size)) else Box(Modifier.graphicsLayer { rotationZ = dizzy.value }) { ConsoleButton(
                    if (mic) ClIcons.Mic else ClIcons.MicOff,
                    when { listenOnly -> speakDenied; serverMuted -> "Your microphone has been muted by a moderator"; mic -> "Mute"; else -> "Unmute" },
                    if (mic) ConsoleTone.Neutral else ConsoleTone.Off, size,
                    enabled = !listenOnly,
                    onClick = {
                        if (serverMuted && !mic) android.widget.Toast.makeText(context, "You've been server muted — you can't override this", android.widget.Toast.LENGTH_SHORT).show()
                        else { chat.cipherline.nativeapp.ui.CallEggs.micToggled(); CallManager.setMic(!mic) }
                    },
                ) }
                // Audio button (owner L5): tap = deafen (as before); hold = where the sound goes (speaker / earpiece / headset /
                // Bluetooth), shown as a small badge on the button.
                if (showDeafen) Box {
                    ConsoleButton(
                        if (deaf || serverDeafened) ClIcons.HeadphonesOff else ClIcons.Headphones,
                        (if (serverDeafened) "You've been server deafened — you can't override this" else if (deaf) "Undeafen" else "Deafen") + ". Audio: ${routeLabel(selectedRoute)}",
                        if (deaf || serverDeafened) ConsoleTone.Off else ConsoleTone.Neutral, size,
                        onClick = {
                            if (serverDeafened) android.widget.Toast.makeText(context, "You've been server deafened — you can't override this", android.widget.Toast.LENGTH_SHORT).show()
                            else CallManager.setDeafened(!deaf)
                        },
                        onLongClick = { call.audio.refresh(); routeOpen = true },
                        longClickLabel = "Choose audio output",
                    )
                    Box(Modifier.align(Alignment.BottomEnd).size(18.dp).background(Cl.Colors.raise, CircleShape).border(1.dp, Color.White.copy(alpha = 0.18f), CircleShape), contentAlignment = Alignment.Center) {
                        ClIcon(routeIcon(selectedRoute), 10.dp, Cl.Colors.text)
                    }
                }
                ConsoleSep(size, vertical = vertical)
                ConsoleButton(
                    if (cam) ClIcons.Video else ClIcons.VideoOff,
                    if (camBlocked != null && !cam) camBlocked else if (!paidVideo) videoLockedCopy else if (cam) "Turn camera off" else "Turn camera on",
                    if (cam) ConsoleTone.Live else if (camBlocked != null) ConsoleTone.Off else ConsoleTone.Neutral, size,
                    onClick = {
                        if (camBlocked != null && !cam) { android.widget.Toast.makeText(context, camBlocked, android.widget.Toast.LENGTH_SHORT).show(); return@ConsoleButton }
                        // Free tier is audio-only (the token enforces it); say why instead of failing silently.
                        if (!paidVideo) chat.cipherline.nativeapp.ui.Billing.promptUpgrade("video")   // Pro explainer sheet (CTA → web)
                        else if (cam) CallManager.setCamera(false) else CallPermission.camera { CallManager.setCamera(true) }
                    },
                )
                if (!shareInMore) ScreenShareButton(call, paidShare, size, uniffi.cl_ffi.callVideoLockedCopy(true), blocked = shareBlocked) // calls-os hook: share your screen
                ConsoleButton(ClIcons.MoreVertical, "More options", ConsoleTone.Neutral, size, onClick = { moreOpen = true })
                ConsoleSep(size, wide = true, vertical = vertical)
                ConsoleButton(ClIcons.PhoneHangUp, "Leave Call", ConsoleTone.Danger, size, onClick = onLeave, label = if (roomForLabel) "Leave" else null)
            }
            if (vertical) Column(capsule, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(gap)) { buttons() }
            else Row(capsule, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(gap)) { buttons() }
        }
    }

    if (fullscreen != null && !inPip) {
        // The one on screen gets the HIGH layer; its swipe neighbours the low one (so a swipe shows a picture at once);
        // everything else is off (a 9-camera call would otherwise decode every camera behind the fullscreen one).
        val fsKeys = fsSources.map(::fsKey)
        LaunchedEffect(fullscreen, fsKeys) {
            val i = fsKeys.indexOf(fullscreen).coerceAtLeast(0)
            val near = fsKeys.subList((i - 1).coerceAtLeast(0), (i + 2).coerceAtMost(fsKeys.size)).toSet() - fullscreen!!
            call.setVideoPlan(StageLayout.quality(choice.plan ?: StageLayout.plan(emptyList()), fullscreen = fullscreen, neighbours = near))
        }
        // calls-3 (#5): measured on 561f9bc (screenrecord, 30 fps): tap → the CHAT under the call showed for ~0.4 s (this page left
        // composition before the fullscreen window existed), then a black window, then the picture ~0.55 s after the tap. Now the
        // page's place is held by the tapped frame at once (same Fit framing as the viewer), so there is never a gap to see through.
        Box(Modifier.fillMaxSize().background(Color.Black), contentAlignment = Alignment.Center) {
            fsPeek?.takeIf { it.first == fullscreen }?.let { (_, img) -> androidx.compose.foundation.Image(img, null, contentScale = androidx.compose.ui.layout.ContentScale.Fit, modifier = Modifier.fillMaxSize()) }
        }
        FullscreenViewer(call, fsSources, fullscreen!!, ::extras, onCurrent = { if (it != fullscreen) fullscreen = it }, onOptions = { menuFor = it.identity }, keyOf = ::fsKey,
            callControls = { v -> Console(vertical = v) }, peek = fsPeek) { fullscreen = null; fsPeek = null }
        return@CompositionLocalProvider
    }
    // Call chrome (header + console) hides itself while you look at video: in Focus, and in landscape. Any tap brings it back;
    // it never hides under TalkBack (a control on a timer can't be found by touch) or in the people list.
    var chromeShown by remember { mutableStateOf(true) }
    var chromeTouch by remember { mutableIntStateOf(0) }
    val reduceMotion = chat.cipherline.nativeapp.design.LocalReduceMotion.current
    val a11yOn = remember(context) { (context.getSystemService(android.content.Context.ACCESSIBILITY_SERVICE) as? android.view.accessibility.AccessibilityManager)?.isTouchExplorationEnabled == true }
    BoxWithConstraints(Modifier.fillMaxSize().background(Cl.Colors.abyss)) {
    if (CallRx.log) androidx.compose.runtime.SideEffect { CallRx.pageCompositions++ } // dev measuring only
    val landscape = maxWidth > maxHeight
    val videoStage = stageMode == StageLayout.Mode.Grid || stageMode == StageLayout.Mode.Focus
    // Only the landscape HEADER hides (seen live in portrait: hiding the console moved the filmstrip under a finger
    // that was on its way to a Watch button — the opposite of "nothing moves under your finger").
    val autoHide = !a11yOn && !inPip && landscape && videoStage
    LaunchedEffect(autoHide, chromeShown, chromeTouch) {
        if (!autoHide) chromeShown = true
        else if (chromeShown) { kotlinx.coroutines.delay(6_000); chromeShown = false }
    }
    val showChrome = chromeShown || !autoHide
    val chromeEnter = if (reduceMotion) androidx.compose.animation.EnterTransition.None else androidx.compose.animation.fadeIn(tween(Cl.Timings.press.toInt())) + androidx.compose.animation.expandVertically()
    val chromeExit = if (reduceMotion) androidx.compose.animation.ExitTransition.None else androidx.compose.animation.fadeOut(tween(Cl.Timings.plainExit.toInt())) + androidx.compose.animation.shrinkVertically()
    // Tap on the focused item: landscape shows / hides the header; portrait opens it full screen (tap to enlarge).
    // calls-3 (#1): swipe DOWN anywhere on the page minimises (CallGestures.kt) — it used to be the header only.
    val pullState = rememberPullToMinimize(onMinimize)
    val toggleChrome = { if (autoHide) { chromeShown = !chromeShown; chromeTouch++ } else choice.plan?.main?.let { m -> if (m.kind != StageLayout.Kind.ShareGate) openFs(m.key) } }

    @Composable fun Header() {
        // Header: minimise, the call name, the E2EE line + timer, the Grid | Focus switch, connection, the head count.
        // calls-3: the swipe-down to minimise is the whole page's now (pullToMinimize on the page below).
        Row(Modifier.fillMaxWidth().padding(start = 4.dp, end = 8.dp, top = if (landscape) 0.dp else 6.dp, bottom = if (landscape) 2.dp else 8.dp), verticalAlignment = Alignment.CenterVertically) {
            if (onMinimize != null) ClIconButton(ClIcons.ChevronDown, onClick = onMinimize, contentDescription = "Minimize call")
            else Spacer(Modifier.width(12.dp))
            // The title block also opens the call stats (the connection bars ride the status line; their own 48 dp button
            // left no room for the title once the Grid | Focus switch joined the header).
            val myQ = tiles.firstOrNull { it.isLocal }?.quality ?: CallRoom.Quality.Unknown
            Column(Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).clickable(onClickLabel = "Call stats") { statsOpen = true }.padding(vertical = 2.dp)
                .semantics(mergeDescendants = true) { contentDescription = "$title. Connection ${qualityLabel(myQ)}. Call stats"; role = androidx.compose.ui.semantics.Role.Button }) {
                ClText(title, role = Cl.Roles.topBarTitle, maxLines = 1)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    SignalBars(myQ, 12.dp); Spacer(Modifier.width(6.dp))
                    val failing = remotes.any { it.e2ee == CallRoom.E2ee.Failed }
                    val status = when {
                        phase == CallRoom.Phase.Connecting -> "Connecting…"
                        shownPhase == CallRoom.Phase.Reconnecting -> "Reconnecting…"
                        remotes.isEmpty() -> if (source != null && source !is CallManager.Source.Dm) "Waiting for others to join…" else "Calling…"
                        failing -> "Not everyone is encrypted"
                        secured -> "Encrypted"   // desktop CallEncryptionIndicator wording; the long form was cut off beside the timer
                        else -> "Securing call…"
                    }
                    val live = phase == CallRoom.Phase.Connected
                    val tint = when { !live -> Cl.Colors.glow; failing -> Cl.Colors.danger; secured -> Cl.Colors.lume; else -> Cl.Colors.faint }
                    // Desktop shows the padlock only for a key this device really holds; never a padlock while someone is in the clear.
                    if (failing && live) { ClIcon(ClIcons.ShieldAlert, 11.dp, tint); Spacer(Modifier.width(4.dp)) }
                    else if (live && (secured || remotes.isEmpty())) {
                        ClIcon(ClIcons.Lock, 11.dp, if (secured) Cl.Colors.lume else Cl.Colors.faint)
                        Spacer(Modifier.width(4.dp))
                    }
                    ClText(status, role = Cl.Roles.rowSub, color = tint, maxLines = 1, modifier = Modifier.weight(1f, fill = false))
                    // Its own scope: the once-a-second tick recomposes the timer only, not the whole call page.
                    since?.let { CallTimer(it) }
                }
            }
            // Grid | Focus — on the call page itself whenever there is video to arrange (it used to be buried in More).
            if (videoStage && (choice.plan?.let { it.items.size + it.audio.size } ?: 0) >= 2) {
                LayoutSwitch(stageMode!!,
                    onGrid = { choice.userMode = StageLayout.UserMode.Grid; choice.focusKey = null; pinned = null; chromeTouch++ },
                    onFocus = { choice.userMode = StageLayout.UserMode.Focus; chromeTouch++ })
                Spacer(Modifier.width(4.dp))
            }
            Row(
                Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(50)).clickable { peopleOpen = true }.padding(vertical = 6.dp)
                    .background(Color.White.copy(alpha = 0.06f), RoundedCornerShape(50)).padding(horizontal = 10.dp, vertical = 5.dp)
                    .semantics(mergeDescendants = true) { contentDescription = "${tiles.size} in call. Show everyone"; role = androidx.compose.ui.semantics.Role.Button },
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ClIcon(ClIcons.Users, 13.dp, Cl.Colors.muted); Spacer(Modifier.width(5.dp))
                ClText("${tiles.size}", CallLook.timer, color = Cl.Colors.muted)
            }
        }
    }

    @Composable fun Notices() = CallNotices(
        reconnecting = shownPhase == CallRoom.Phase.Reconnecting,
        listenOnly = listenOnly,
        undecryptable = remotes.filter { it.e2ee == CallRoom.E2ee.Failed }.map { it.name },
        speakDenied = speakDenied.removeSuffix("."),
    )

    @Composable fun Stage(modifier: Modifier) {
        // android-call-2 (owner 2026-11-20): no floating self-preview — your camera is a tile like everyone else's (StageLayout).
        val dm = source as? CallManager.Source.Dm
        Box(modifier.padding(horizontal = if (landscape) 4.dp else 12.dp, vertical = 4.dp)) {
            val ringing = dm != null && remotes.isEmpty() && phase == CallRoom.Phase.Connected
            if (ringing) {
                LaunchedEffect(Unit) { call.setVideoPlan(emptyMap()) }
                val callee = rememberIo(dm) { Core.engine.conversation(dm!!.conversationId) }
                RingingTile(callee?.otherUserId ?: dm!!.conversationId, callee?.title ?: title, Modifier.fillMaxSize())
            } else CallStage(
                call, tiles, choice, ::extras, landscape, inPip,
                onItemTap = { t, kind ->
                    chromeTouch++
                    // Your own picture: tap = see it big (owner 2026-11-16).
                    // calls-3 (#5): someone's picture in the GRID opens full screen in one tap (it used to focus it first, and only a
                    // second tap — each after the double-tap wait — went full screen). In the Focus filmstrip a tap still swaps who is big.
                    val k = StageLayout.key(t.identity, kind)
                    val hasPicture = if (kind == StageLayout.Kind.Share) t.screen != null else t.camera != null
                    if (t.isLocal) { if (t.camera != null) openFs(StageLayout.key(t.identity, StageLayout.Kind.Camera)) }
                    else if (hasPicture && choice.plan?.mode == StageLayout.Mode.Grid && fsSources.any { fsKey(it) == k }) openFs(k)
                    else { choice.focusKey = k; if (pinned != null) pinned = t.identity }
                },
                onMenu = { menuFor = it.identity },
                onFullscreen = { t, kind -> openFs(StageLayout.key(t.identity, kind)) },
                onPeople = { peopleOpen = true },
                onChrome = { toggleChrome() },
            )
        }
    }

    if (!landscape) Column(Modifier.fillMaxSize().pullToMinimize(pullState).graphicsLayer { val pulled = pullState?.offset?.value ?: 0f; translationY = pulled; alpha = 1f - (pulled / 1600f).coerceIn(0f, 0.35f) }.statusBarsPadding().navigationBarsPadding()) {
        androidx.compose.animation.AnimatedVisibility(showChrome, enter = chromeEnter, exit = chromeExit) { Header() }
        Notices()
        Stage(Modifier.weight(1f).fillMaxWidth())
        chat.cipherline.nativeapp.calls.annotation.AnnotationRequestsDock(Modifier.fillMaxWidth().padding(bottom = 6.dp)) // lane annotation: Allow / Decline
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CallOsStatus() } // calls-os hook: "You're sharing your screen · Stop" + the audio-health pill
        androidx.compose.animation.AnimatedVisibility(showChrome, enter = chromeEnter, exit = chromeExit) { Console(vertical = false) }
    } else Row(Modifier.fillMaxSize().pullToMinimize(pullState).graphicsLayer { val pulled = pullState?.offset?.value ?: 0f; translationY = pulled; alpha = 1f - (pulled / 1600f).coerceIn(0f, 0.35f) }.statusBarsPadding().navigationBarsPadding().displayCutoutPadding()) {
        Column(Modifier.weight(1f).fillMaxHeight()) {
            androidx.compose.animation.AnimatedVisibility(showChrome, enter = chromeEnter, exit = chromeExit) { Header() }
            Notices()
            Stage(Modifier.weight(1f).fillMaxWidth())
            chat.cipherline.nativeapp.calls.annotation.AnnotationRequestsDock(Modifier.fillMaxWidth().padding(bottom = 6.dp)) // lane annotation
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { CallOsStatus() }
        }
        // The rail stays in landscape (it only costs ~10 % of the width and keeps Leave / mute one tap away); the header hides.
        Console(vertical = true)
    }
    }

    }
    menuFor?.let { id ->
        val t = tiles.firstOrNull { it.identity == id }
        if (t == null) { menuFor = null; return@let }
        // calls-3 (#9): one compact sheet — settings as tiles, moderation in place (no second "Moderation…" sheet).
        val ids = server.ids
        CallPersonSheet(
            t, focused = choice.plan?.main?.id == id && choice.plan?.mode == StageLayout.Mode.Focus, pinned = pinned == id,
            mod = if (server.canModerate && ids != null) roster[id]?.let { m -> CallModContext(ids.first, m, ids.second, ids.third) } else null,
            onFocus = {
                val itemKey = StageLayout.key(id, if (t.screen != null) StageLayout.Kind.Share else StageLayout.Kind.Camera)
                if (choice.plan?.main?.id == id && choice.plan?.mode == StageLayout.Mode.Focus) { choice.focusKey = null; choice.userMode = StageLayout.UserMode.Grid; if (pinned == id) pinned = null }
                else choice.focusKey = itemKey
            },
            // Pin = focus that stays (desktop pin): the item keeps the stage until unpinned, whoever talks.
            onPin = {
                if (pinned == id) { pinned = null; choice.focusKey = null }
                else { pinned = id; choice.focusKey = StageLayout.key(id, if (t.screen != null) StageLayout.Kind.Share else StageLayout.Kind.Camera) }
            },
            onHideVideo = { call.setVideoHidden(id, it) },
            onProfile = { onMinimize?.invoke(); chat.cipherline.nativeapp.ui.ProfileNav.open(if (t.isLocal) Core.me else id) },
            onDismiss = { menuFor = null },
            onWatch = { call.watchShare(id) },
            onStopWatching = { call.stopWatching(id); if (choice.focusKey == StageLayout.key(id, StageLayout.Kind.Share)) choice.focusKey = null },
            onReport = { reportUserFor = id to t.name },
            onFill = { call.setFill(id, it) },
            onNickname = server.ids?.takeIf { t.isLocal && canNick }?.let { ids2 -> { nickFor = ids2.first } },
        )
    }
    nickFor?.let { sid ->
        var nick by remember { mutableStateOf("") }
        androidx.compose.runtime.LaunchedEffect(sid) { nick = runCatching { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.myNickname(sid) } }.getOrNull() ?: "" }
        var err by remember { mutableStateOf<String?>(null) }
        val sc = androidx.compose.runtime.rememberCoroutineScope()
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { nickFor = null },
            title = { ClText("Change Nickname", Cl.Roles.title) },
            text = { chat.cipherline.nativeapp.design.ClInput(nick, { nick = it.take(32); err = null }, label = "Nickname", placeholder = "Your username", helper = "${nick.length}/32 · Leave empty to go back to your username. Only applies to this server.", error = err) },
            confirmButton = { chat.cipherline.nativeapp.design.ClButton("Save", { sc.launch { runCatching { kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { Core.engine.setMyNickname(sid, nick.trim().ifEmpty { null }) } }.onSuccess { nickFor = null }.onFailure { err = it.message ?: "Failed to save nickname" } } }) },
            dismissButton = { chat.cipherline.nativeapp.design.ClButton("Cancel", { nickFor = null }, variant = chat.cipherline.nativeapp.design.ClButtonVariant.Ghost) },
            containerColor = Cl.Colors.deep, tonalElevation = 0.dp, shape = androidx.compose.foundation.shape.RoundedCornerShape(14.dp), modifier = Modifier.border(1.dp, Cl.Colors.border, androidx.compose.foundation.shape.RoundedCornerShape(14.dp)), // popup surface spec (member-card)
        )
    }
    reportUserFor?.let { (uid, uname) -> chat.cipherline.nativeapp.ui.ReportSheet(uid, uname) { reportUserFor = null } }
    modFor?.let { m ->
        val (sid, callId, channelId) = server.ids ?: return@let
        chat.cipherline.nativeapp.ui.MemberCallSheet(sid, m, callId = callId, channelId = channelId, onDismiss = { modFor = null })
    }
    // U9: "Report call quality…" -> the Report a problem page, category preselected (screen share while sharing, else call audio), trigger in_call.
    var reportOpen by remember { mutableStateOf(false) }
    if (reportOpen) androidx.compose.ui.window.Dialog(onDismissRequest = { reportOpen = false }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
        // call-popups-dark: Report a problem is the app's own full page (also in Settings), not a call pop-up: it follows the theme,
        // its bar icons too (the dialog window kept the call's light icons: white on cream under a light theme).
        val dv = androidx.compose.ui.platform.LocalView.current
        val wantDark = chat.cipherline.nativeapp.design.StatusBarTone.surfaceWantsDark
        androidx.compose.runtime.LaunchedEffect(wantDark) {
            generateSequence(dv.parent) { it.parent }.filterIsInstance<androidx.compose.ui.window.DialogWindowProvider>().firstOrNull()?.window?.let { w ->
                androidx.core.view.WindowCompat.getInsetsController(w, w.decorView).run { isAppearanceLightStatusBars = wantDark; isAppearanceLightNavigationBars = wantDark }
            }
        }
        androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides false) { chat.cipherline.nativeapp.ui.ReportProblemPage(chat.cipherline.nativeapp.ui.ReportRequest(if (call.screenOn.value) "screen_share" else "call_audio", "in_call"), onClose = { reportOpen = false }) }
    }
    if (statsOpen) CallStatsSheet(call) { statsOpen = false }
    if (shareQualityOpen) ShareQualitySheet(call) { shareQualityOpen = false }
    if (routeOpen) AudioRouteSheet(call) { routeOpen = false }
    if (peopleOpen) ParticipantListSheet(tiles, ::extras, onPick = { menuFor = it.identity }, call = call.takeIf { source != null && source !is CallManager.Source.Dm }) { peopleOpen = false }
    if (shareMoved) ScreenShareButton(call, paidShare, 48.dp, uniffi.cl_ffi.callVideoLockedCopy(true), inMenu = true, menuRequest = shareRequest, blocked = shareBlocked)
    if (moreOpen) CallMoreSheet(
        callMoreEntries(shareMoved = shareMoved, sharing = call.screenOn.value, cameraAllowed = paidVideo && camBlocked == null, serverCall = server.ids?.second != null, canReport = true),
        onAudioOutput = { call.audio.refresh(); routeOpen = true },
        onShare = { shareRequest++ },
        onShareQuality = { shareQualityOpen = true },
        onCameraQuality = { cameraQualityOpen = true },
        onServerCall = { serverCallOpen = true },
        onStats = { statsOpen = true },
        onReport = { reportOpen = true },
    ) { moreOpen = false }
    if (cameraQualityOpen) CameraQualitySheet(call) { cameraQualityOpen = false }
    if (serverCallOpen) server.ids?.let { (sid, callId, channelId) -> if (callId != null) chat.cipherline.nativeapp.ui.InCallServerCallSheet(sid, channelId, callId) { serverCallOpen = false } else serverCallOpen = false }
}

/** The running call time in its own recomposition scope (it ticks every second; the page must not). */
@Composable
private fun CallTimer(since: Long) {
    val now = rememberSecondTicker()
    ClText(" · " + callDuration(since, now), CallLook.timer, color = Cl.Colors.faint)
}

/** Server-call context for the page: role colours, moderation rights, SPEAK copy. */
private class ServerContext(val colors: Map<String, Color>, val canModerate: Boolean, val speakDenied: String, val ids: Triple<String, String?, String>?)

@Composable
private fun rememberServerContext(source: CallManager.Source?): ServerContext = rememberIo(source) {
    val (sid, callId, channelId) = when (source) {
        is CallManager.Source.Huddle -> Triple(source.serverId, source.callId, source.huddleId)
        is CallManager.Source.Voice -> Triple(source.serverId, null, source.channelId)
        else -> Triple(null, null, null)
    }
    if (sid == null || channelId == null) return@rememberIo ServerContext(emptyMap(), false, "You don't have permission to speak in this channel", null)
    val info = runCatching { Core.engine.callsChannelInfo(sid, channelId) }.getOrNull()
    val colors = runCatching { Core.engine.memberRoleColors(sid) }.getOrDefault(emptyMap())
        .mapNotNull { (k, v) -> chat.cipherline.nativeapp.ui.parseHexColor(v)?.let { k to it } }.toMap()
    ServerContext(colors, info?.canModerateMedia == true || info?.canManageMembers == true, info?.speakDeniedMessage ?: "You don't have permission to speak in this channel", Triple(sid, callId, channelId))
} ?: ServerContext(emptyMap(), false, "You don't have permission to speak in this channel", null)

/** Per-person server-call state (deafened, server mute…) keyed by user id; empty for DMs. */
@Composable
private fun rememberRoster(source: CallManager.Source?): Map<String, VoiceMemberFfi> {
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(source) {
        if (source == null || source is CallManager.Source.Dm) return@LaunchedEffect
        Core.events.collect { if (it is EngineEventFfi.VoiceStateChanged || it is EngineEventFfi.CallMediaState) tick++ }
    }
    return rememberIo(source, tick) {
        when (source) {
            is CallManager.Source.Huddle -> Core.engine.huddleCalls(source.huddleId).firstOrNull { it.callId == source.callId }?.members.orEmpty()
            is CallManager.Source.Voice -> Core.engine.voiceMembers(source.channelId)
            else -> emptyList()
        }.associateBy { it.userId }
    } ?: emptyMap()
}

