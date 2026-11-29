package chat.cipherline.nativeapp

import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.statusBars
import android.os.Bundle
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.lifecycle.lifecycleScope
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.saveable.rememberSaveable
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.GalleryScreen
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.launch
import uniffi.cl_ffi.SelfTestReport
import uniffi.cl_ffi.coreVersion
import uniffi.cl_ffi.runCryptoSelfTest

class MainActivity : ComponentActivity() {
    // Any touch or key counts as "using the app" for Screen Lock's inactivity timer and for presence idle.
    override fun onUserInteraction() {
        super.onUserInteraction()
        chat.cipherline.nativeapp.ui.ScreenLock.touch()
        chat.cipherline.nativeapp.ui.PresenceIdle.touch()
    }

    // smooth-android: a finger on the screen asks for the panel's top refresh rate (design/FrameRate.kt); observes only, never consumes.
    override fun dispatchTouchEvent(ev: android.view.MotionEvent): Boolean {
        chat.cipherline.nativeapp.design.FrameRate.onTouch(ev)
        return super.dispatchTouchEvent(ev)
    }

    override fun onPause() {
        super.onPause()
        chat.cipherline.nativeapp.design.FrameRate.detach(this)
    }

    // A dialog / sheet / menu window on top takes focus (its touches never reach onUserInteraction): PresenceIdle treats that as being here.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        chat.cipherline.nativeapp.ui.PresenceIdle.windowFocused = hasFocus
        if (hasFocus) chat.cipherline.nativeapp.ui.PresenceIdle.touch()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        chat.cipherline.nativeapp.core.DeviceClass.init(this)   // perf-1: low-end phones get cheaper decoration (core/DeviceClass.kt)
        chat.cipherline.nativeapp.core.PerfTierMonitor.init(this)   // speed round: the live tier = RAM class + Battery Saver + thermal status (core/PerfTier.kt)
        chat.cipherline.nativeapp.ui.LockTrace.mark("onCreate")
        // Decrypted copies left by an earlier Share go at app start: directory listing + recursive delete, so off the main thread (nothing shares at launch).
        val appCtx = applicationContext
        Thread { chat.cipherline.nativeapp.ui.purgeShared(appCtx) }.apply { priority = Thread.MIN_PRIORITY; isDaemon = true }.start()
        // The app is dark-only: light status/navigation icons over the abyss.
        // First launch after the React Native → native update: import RN's account and history
        // off the main thread behind a progress screen, then restart this activity into the app.
        if (!chat.cipherline.nativeapp.core.Core.isOpen && chat.cipherline.nativeapp.core.RnMigration.pending(this)) {
            enableEdgeToEdge(SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
            setContent { chat.cipherline.nativeapp.ui.UpdatingScreen() }
            Thread { chat.cipherline.nativeapp.core.Core.open(applicationContext); runOnUiThread { recreate() } }.start()
            return
        }
        chat.cipherline.nativeapp.ui.PerfWatch.start()
        // Uncaught exceptions are kept for the next launch's "send a crash report?" (ui/Diagnostics.kt).
        chat.cipherline.nativeapp.ui.CrashReporter.install(this)
        chat.cipherline.nativeapp.ui.PerfLog.start()
        // Storage that can't be opened gets its own screen (locked / corrupted / read failed), never a crash loop.
        chat.cipherline.nativeapp.ui.StorageGuard.open(applicationContext)?.let { problem ->
            enableEdgeToEdge(SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
            setContent { chat.cipherline.nativeapp.ui.StorageProblemScreen(problem, onRetry = { recreate() }, onFresh = { chat.cipherline.nativeapp.ui.StorageGuard.startFresh(applicationContext); recreate() }) }
            return
        }
        chat.cipherline.nativeapp.ui.LockTrace.mark("storage-open")
        chat.cipherline.nativeapp.core.LaunchPrefetch.start()   // speed round: Home's first-frame reads, on a worker, before the first composition
        if (chat.cipherline.nativeapp.ui.LockTrace.on) window.decorView.viewTreeObserver.addOnPreDrawListener(object : android.view.ViewTreeObserver.OnPreDrawListener {
            override fun onPreDraw(): Boolean { chat.cipherline.nativeapp.ui.LockTrace.mark("first-draw"); window.decorView.viewTreeObserver.removeOnPreDrawListener(this); return true }
        })
        chat.cipherline.nativeapp.core.Push.ensureChannels(this)
        chat.cipherline.nativeapp.near.Near.init(this)   // proximity sign-in: no-op unless built with CL_NEAR_SIGNIN=1
        chat.cipherline.nativeapp.calls.CallManager.init(this)
        // calls-os hooks: PiP target + show-over-lock-screen only while a call rings / is up.
        chat.cipherline.nativeapp.calls.Pip.attach(this)
        chat.cipherline.nativeapp.calls.CallOs.bindLockScreen(this, lifecycleScope)
        if (!chat.cipherline.nativeapp.ui.ThemeLinks.from(intent)) openInviteLink(intent)   // a theme link (App Link / cipherline://theme) opens the theme preview
        DevHooks.onIntent(this, intent)
        // Privacy → "Hide from screenshots & recordings" (FLAG_SECURE), before the first frame.
        chat.cipherline.nativeapp.ui.applyScreenCaptureProtection(this, runCatching { chat.cipherline.nativeapp.core.Core.engine.setting(chat.cipherline.nativeapp.ui.SCREEN_CAPTURE_KEY) == "true" }.getOrDefault(false))
        // App themes (docs/specs/app-themes.md): the stored theme is on the very first frame (window background too).
        chat.cipherline.nativeapp.ui.AppThemes.boot(this)
        enableEdgeToEdge(SystemBarStyle.dark(android.graphics.Color.TRANSPARENT), SystemBarStyle.dark(android.graphics.Color.TRANSPARENT))
        // `adb shell am start … --es page buttons` opens a gallery page directly (screenshots).
        setContent { chat.cipherline.nativeapp.design.ProvideA11y(Unit) {   // Settings → Accessibility app-wide (interface size, font, motion); design/A11y.kt
            chat.cipherline.nativeapp.design.FrameRate.BindView()   // smooth-android: the view that carries the API 35+ frame-rate vote
            // Dev-stack builds only: `--es page <name>` opens a dev screen (DevHooks; an empty stub in staging / prod).
            val dev = DevHooks.page(intent)
            if (dev != null) {
                DevHooks.PageHost(this@MainActivity, dev)
            } else {
                val avatars = remember {
                    chat.cipherline.nativeapp.design.AvatarLoader(
                        chat.cipherline.nativeapp.core.Avatars::cached,
                        chat.cipherline.nativeapp.core.Avatars::load,
                        chat.cipherline.nativeapp.core.Avatars.generation,
                    )
                }
                androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalAvatarLoader provides avatars, chat.cipherline.nativeapp.design.LocalAvatarDecor provides chat.cipherline.nativeapp.ui.AvatarDecorStore) { chat.cipherline.nativeapp.ui.AppThemeHost { AppRoot() } }
            }
        } }
    }

    // Picture-in-Picture (calls-os): enter on leave (Android 11-), track the mode for PipOverlay.
    override fun onUserLeaveHint() { super.onUserLeaveHint(); chat.cipherline.nativeapp.calls.Pip.onUserLeaveHint(this) }
    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: android.content.res.Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        chat.cipherline.nativeapp.calls.Pip.onModeChanged(isInPictureInPictureMode)
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        if (!chat.cipherline.nativeapp.ui.ThemeLinks.from(intent)) openInviteLink(intent)
        DevHooks.onIntent(this, intent)
        // Notification taps and Answer arrive through the non-exported NotificationTrampoline (core/NotificationTrampoline.kt),
        // never as extras on this exported activity (security review L-2): nothing here reads conversation_id / answer_call / show_call.
    }

    /**
     * A deep link (App Link or cipherline://): a server invite shows the invite preview (signed
     * in) or is carried through sign-up; a referral is carried to the sign-up form
     * (ui/onboarding/Attribution.kt, desktop signupAttribution).
     */
    private fun openInviteLink(intent: android.content.Intent?) {
        if (intent?.action != android.content.Intent.ACTION_VIEW) return
        val url = intent.dataString ?: return
        val signedIn = chat.cipherline.nativeapp.core.Core.isOpen && chat.cipherline.nativeapp.core.Core.engine.isSignedIn()
        chat.cipherline.nativeapp.ui.onboarding.Attribution.fromLink(url, signedIn) { chat.cipherline.nativeapp.ui.ChatNav.invite.value = it }
        // A referral link tapped while signed in names a person: open their profile (friend button), never the old "for new accounts" dead end.
        if (signedIn) chat.cipherline.nativeapp.ui.FriendLink.codeOf(url)?.let { openFriendLink(it) }
    }

    private fun openFriendLink(code: String) {
        kotlinx.coroutines.CoroutineScope(kotlinx.coroutines.SupervisorJob() + kotlinx.coroutines.Dispatchers.Main).launch {
            if (!chat.cipherline.nativeapp.ui.FriendLink.openProfile(code)) android.widget.Toast.makeText(this@MainActivity, chat.cipherline.nativeapp.ui.FriendLink.NO_MATCH, android.widget.Toast.LENGTH_LONG).show()
        }
    }

    // Screen lock with fingerprint / face: ask for it the moment we are resumed, in parallel with the first composition (ScreenLock.requestBiometric).
    override fun onResume() {
        super.onResume()
        chat.cipherline.nativeapp.design.FrameRate.attach(this)   // smooth-android: high refresh rate while something moves (design/FrameRate.kt)
        chat.cipherline.nativeapp.near.NearNeeds.onResume()   // near sign-in: back from Settings / a permission dialog (no-op with the flag off)
        if (chat.cipherline.nativeapp.core.Core.isOpen && chat.cipherline.nativeapp.core.Core.engine.isSignedIn()) chat.cipherline.nativeapp.ui.ScreenLock.autoBiometric(this, resumed = true)   // once per lock event: a resume after "Use PIN" must not re-ask
    }

    // Foreground ⇄ background: the server stops counting a backgrounded phone's socket as
    // "looking at it" (`active:false` on the heartbeat) and wakes it by push instead.
    override fun onStart() {
        super.onStart()
        chat.cipherline.nativeapp.near.Near.attach(this)
        chat.cipherline.nativeapp.ui.SharedCache.onForeground(applicationContext)
        chat.cipherline.nativeapp.calls.CallService.retryIfPending(applicationContext) // call-audio-crash: a refused call service start
        val core = chat.cipherline.nativeapp.core.Core
        core.uiStarted = true   // battery-3: before the isOpen check, so the event gate in Core never mistakes an early start for background
        if (!core.isOpen) return
        core.releaseHeldConnection()
        chat.cipherline.nativeapp.core.Push.foreground = true
        core.watchNetwork(applicationContext, true)
        if (core.engine.isSignedIn()) {
            core.engine.setAttention(true)
            core.engine.nudge()
            chat.cipherline.nativeapp.core.Push.syncToken(this)
            chat.cipherline.nativeapp.ui.ReviewPrompt.noteOpen()   // rate-the-app: today counts as an open day
        }
    }

    override fun onStop() {
        super.onStop()
        chat.cipherline.nativeapp.near.Near.onBackground()   // Bluetooth is foreground-only
        chat.cipherline.nativeapp.near.Near.detach(this)
        chat.cipherline.nativeapp.ui.SharedCache.onBackground(applicationContext)
        uniffi.cl_ffi.explicitReleaseModel()   // explicit images: drop the sender-side model weights (~10 MB) if a send loaded them; an in-flight check keeps its own copy
        chat.cipherline.nativeapp.core.Push.foreground = false
        chat.cipherline.nativeapp.core.Core.uiStarted = false
        // battery-2: no network callback for a backgrounded app (each capability tick wakes it), unless a call is running.
        if (chat.cipherline.nativeapp.core.Core.isOpen && chat.cipherline.nativeapp.calls.CallManager.state.value !is chat.cipherline.nativeapp.calls.CallManager.State.InCall) chat.cipherline.nativeapp.core.Core.watchNetwork(applicationContext, false)
        if (chat.cipherline.nativeapp.core.Core.isOpen && chat.cipherline.nativeapp.core.Core.engine.isSignedIn()) chat.cipherline.nativeapp.core.Core.engine.setAttention(false)
    }
}

@Composable
private fun AppRoot() {
    chat.cipherline.nativeapp.core.RecompProbe("AppRoot")
    // DEV builds only (`adb shell am start … --ez dt_force_pending true`): shows the waiting-for-approval screen
    // without touching the shared dev API's DEVICE_APPROVAL_REQUIRED. Always false in a prod-server build.
    val forcePending = DevHooks.forcePending(androidx.compose.ui.platform.LocalContext.current as? android.app.Activity)
    val core = chat.cipherline.nativeapp.core.Core
    var signedIn by remember { mutableStateOf(core.engine.isSignedIn() || core.demo) }
    // M-2: while the Screen Lock is up NOTHING may open above it. Every host below that creates its own window (dialog, sheet, popup) or acts on a
    // deep link / share / notification tap is held back until unlock (its state lives outside the host, so it resumes). Only
    // meaningful while signed in: the lock exists only then (ScreenLockHost).
    val lockUp = signedIn && chat.cipherline.nativeapp.ui.ScreenLock.isLocked()
    val scope0 = androidx.compose.runtime.rememberCoroutineScope()
    var endedNotice by remember { mutableStateOf<String?>(null) }
    // The account was deleted: say so, then erase this phone's local copy (ui/StorageLocked.kt).
    var accountDeleted by remember { mutableStateOf(false) }
    // The collector below outlives recompositions: a late SessionEnded while already signed out must not reset the auth flow.
    val signedInNow = androidx.compose.runtime.rememberUpdatedState(signedIn)
    var open by remember { mutableStateOf<uniffi.cl_ffi.ConversationFfi?>(null) }
    var settings by remember { mutableStateOf(false) }
    var openChannel by remember { mutableStateOf<Pair<uniffi.cl_ffi.ServerFfi, uniffi.cl_ffi.ChannelFfi>?>(null) }
    // ux-polish: a `#channel` link (or a channel banner) tapped inside a channel pushes onto this trail,
    // so Back returns to the channel you were reading instead of dropping to the server list.
    val channelTrail = remember { androidx.compose.runtime.mutableStateListOf<Pair<uniffi.cl_ffi.ServerFfi, uniffi.cl_ffi.ChannelFfi>>() }
    LaunchedEffect(openChannel == null) { if (openChannel == null) channelTrail.clear() }
    // Own-device sync, desktop's surface trigger: switching to a channel pulls the saves/pins slot (core keeps the 30 s gap).
    LaunchedEffect(openChannel?.second?.channelId) { if (openChannel != null) chat.cipherline.nativeapp.ui.ownSyncSurface("saves") }
    fun channelBack() { openChannel = channelTrail.removeLastOrNull() }
    // Hoisted so the home page survives opening and closing a thread.
    val pager = androidx.compose.foundation.pager.rememberPagerState(initialPage = chat.cipherline.nativeapp.ui.HOME_DEFAULT_PAGE) { chat.cipherline.nativeapp.design.NavPages.size }
    val context = androidx.compose.ui.platform.LocalContext.current
    val push = chat.cipherline.nativeapp.core.Push
    // Android 13+: ask once signed in (desktop asks on first launch); the answer decides
    // whether the server gets a push token at all.
    val askNotifications = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.RequestPermission(),
    ) { push.syncToken(context) }
    LaunchedEffect(signedIn) {
        chat.cipherline.nativeapp.design.A11y.reload()   // accessibility: the account's choices, or desktop's defaults signed out
        if (!signedIn) return@LaunchedEffect
        // `engine.start()` opens the database and spins up the sync loop: never on the UI thread (a loaded
        // or slow device blocked Main for >5 s there and Android raised "Cipherline isn't responding").
        // presence-wake: say whether the app is on screen BEFORE the gateway exists, and only claim the foreground when the activity really is
        // started (a composition can exist in a created-but-stopped activity); `onStart` / `onStop` keep it true afterwards. The core also
        // carries what it was told across `start()`, so the order no longer matters.
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { core.engine.setAttention(core.uiStarted) }   // (speed round: a worker call; it was a main-thread core call before the first frames settled)
        if (!core.demo) kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { core.start() }
        chat.cipherline.nativeapp.ui.ReviewPrompt.noteOpen()   // rate-the-app: a cold start reaches here after onStart returned early (engine not open yet)
        // share-redo: the newest chats / channels as Direct Share targets in the system share sheet.
        chat.cipherline.nativeapp.share.ShareShortcuts.reported(context)
        chat.cipherline.nativeapp.design.A11y.reload()
        chat.cipherline.nativeapp.ui.EmbedPrefs.reload()   // embeds-render: Compact embeds (this device)
        kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) { core.engine.setAttention(core.uiStarted) }
        if (android.os.Build.VERSION.SDK_INT >= 33 && !push.permitted(context) && core.engine.setting("push.asked") == null) {
            runCatching { core.engine.setSetting("push.asked", "1") }
            askNotifications.launch(android.Manifest.permission.POST_NOTIFICATIONS)
        } else push.syncToken(context)
    }
    LaunchedEffect(Unit) {
        core.events.collect {
            when (it) {
                is uniffi.cl_ffi.EngineEventFfi.SessionEnded -> { if (chat.cipherline.nativeapp.ui.ScreenLock.signingOut) chat.cipherline.nativeapp.ui.ScreenLock.signedOut(); if (it.reason == "Your account was deleted.") { accountDeleted = true; chat.cipherline.nativeapp.ui.auth.AccountSwitchLocal.wipeInBackground(context) }; if (signedInNow.value) { endedNotice = chat.cipherline.nativeapp.ui.auth.sessionEndedNotice(it.reason); chat.cipherline.nativeapp.ui.ReviewPrompt.noteError() }; signedIn = false; settings = false; open = null; openChannel = null; runCatching { chat.cipherline.nativeapp.calls.CallManager.leave() }; push.signedOut(context); chat.cipherline.nativeapp.core.AccountScope.reset(context) }
                // Arrived over the socket: notify (or, with the app open, just mark them seen).
                is uniffi.cl_ffi.EngineEventFfi.MessagesChanged -> withContext(Dispatchers.IO) { runCatching { push.onForegroundMessages(context) } }
                // Read on another device (or in a thread): the banners for it go too.
                is uniffi.cl_ffi.EngineEventFfi.ServersChanged, is uniffi.cl_ffi.EngineEventFfi.ConversationsChanged -> {
                    withContext(Dispatchers.IO) { runCatching { push.pruneRead(context) } }
                    // The chat on screen was left / removed on ANOTHER device of this account: close it (and say why).
                    val shown = open
                    if (it is uniffi.cl_ffi.EngineEventFfi.ConversationsChanged && shown != null && shown.kind != "channel" && !withContext(Dispatchers.IO) { runCatching { core.engine.conversationExists(shown.id) }.getOrDefault(true) }) {
                        open = null
                        push.dismiss(context, shown.id)
                        android.widget.Toast.makeText(context, "You're no longer in ${shown.displayName.ifEmpty { shown.title ?: "this chat" }}.", android.widget.Toast.LENGTH_LONG).show()
                    }
                }
                // Someone may have a new profile picture; a new friend request may need a banner.
                is uniffi.cl_ffi.EngineEventFfi.FriendsChanged -> {
                    chat.cipherline.nativeapp.core.Avatars.invalidate()
                    withContext(Dispatchers.IO) { runCatching { push.postFriendRequests(context) } }
                }
                else -> {}
            }
        }
    }
    // A tapped notification opens its conversation.
    val request by push.openRequests.collectAsState()
    LaunchedEffect(request, signedIn, lockUp) {
        val id = request ?: return@LaunchedEffect
        if (!signedIn || lockUp) return@LaunchedEffect
        // A friend-request banner: land on the Friends page.
        if (id == chat.cipherline.nativeapp.core.Push.OPEN_FRIENDS) {
            push.openRequests.value = null
            settings = false; open = null; openChannel = null
            pager.scrollToPage(chat.cipherline.nativeapp.design.NavPages.indexOfFirst { it.id == "friends" }.coerceAtLeast(0))
            return@LaunchedEffect
        }
        chat.cipherline.nativeapp.core.ClLog.i("ClChanNav", "request $id signedIn=$signedIn")
        // conv-state ROOT CAUSE of "tapping a #channel link does nothing": this effect is keyed on `request`, and it used to
        // clear `request` (openRequests = null) BEFORE the second suspending lookup, which restarted the effect and cancelled
        // it right there: a conversation (no later suspension) opened, a channel never did. Both lookups happen first now and
        // nothing suspends after the request is cleared.
        var selectedServer: String? = null
        val (conv, ch) = withContext(Dispatchers.IO) {
            val c = core.engine.conversation(id)
            val h = if (c != null) null else core.engine.servers()?.firstNotNullOfOrNull { s -> core.engine.serverLayout(s.serverId)?.channels?.firstOrNull { it.channelId == id }?.let { s to it } }
            // notif-back: the server the Servers tab shows now (the saved selection, else the first), to know whether Back needs a new one.
            if (h != null) selectedServer = runCatching { core.engine.setting("servers.last_selected") }.getOrNull()?.takeIf { it.isNotEmpty() } ?: core.engine.servers()?.firstOrNull()?.serverId
            c to h
        }
        push.openRequests.value = null
        if (conv != null) { settings = false; openChannel = null; open = conv; return@LaunchedEffect }
        // A server channel's banner (mention / message) or a `#channel` link: open that channel.
        // A Calls / voice channel opens the call UI, never a text thread (srv-calls).
        chat.cipherline.nativeapp.core.ClLog.i("ClChanNav", "resolved ${ch?.second?.name} kind=${ch?.second?.kind}")
        if (ch != null && ch.second.kind != "text") { chat.cipherline.nativeapp.ui.ServerCallNav.open(ch.first.serverId, ch.second); return@LaunchedEffect }
        if (ch != null) {
            val from = openChannel
            // The link names the channel already on screen: say so rather than doing nothing.
            if (from != null && from.second.channelId == ch.second.channelId && open == null && !settings)
                android.widget.Toast.makeText(context, "You’re already in #${ch.second.name}.", android.widget.Toast.LENGTH_SHORT).show()
            // ui-3 #17 (owner 2026-11-17): a `#channel` LINK replaces the channel you were in — Back then lands on that
            // server's channel list (the linked channel's server, selected on the Servers tab), not the previous channel.
            // A banner (mention / message notification) still stacks, as before.
            val viaLink = chat.cipherline.nativeapp.ui.ChannelNav.lastTapped == id
            if (viaLink) chat.cipherline.nativeapp.ui.ChannelNav.lastTapped = null
            // notif-back: Back must land on THIS channel's server list. The decision (stack over an open channel / select the server) is
            // ChannelOpenPlan; selecting is a state write (the Servers tab selects it on its next frame), never an animation of its own.
            val plan = chat.cipherline.nativeapp.ui.ChannelOpenPlan.plan(from?.second?.channelId, ch.second.channelId, open != null, settings, viaLink, selectedServer, ch.first.serverId)
            if (plan.stack) channelTrail.add(from!!)
            if (plan.selectServer) {
                scope0.launch(Dispatchers.IO) { runCatching { core.engine.setSetting("servers.last_selected", ch.first.serverId) } }
                chat.cipherline.nativeapp.ui.ChatNav.selectServer.value = ch.first.serverId
            }
            settings = false; open = null; openChannel = ch
            if (plan.jumpToServers) pager.scrollToPage(chat.cipherline.nativeapp.design.NavPages.indexOfFirst { it.id == "servers" }.coerceAtLeast(0))
        } else if (chat.cipherline.nativeapp.ui.ChannelNav.lastTapped == id) {
            // A `#channel` link whose channel went away (deleted / no longer visible) since it was drawn.
            android.widget.Toast.makeText(context, "That channel isn’t available.", android.widget.Toast.LENGTH_SHORT).show()
        }
    }
    val rootScope = androidx.compose.runtime.rememberCoroutineScope()
    // Settings at a pane (the "Finish setting up" checklist).
    val settingsPane by chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.collectAsState()
    LaunchedEffect(settingsPane) { if (settingsPane != null) { open = null; openChannel = null; settings = true } }
    // The first-run setup (resumes from the core's marker, or the server's username_pending).
    var setupChecked by remember(signedIn) { mutableStateOf(false) }
    val setupActive by chat.cipherline.nativeapp.ui.onboarding.OnboardingGate.active.collectAsState()
    // A server invite carried through sign-up: the join prompt once the account is ready.
    val attrVersion by chat.cipherline.nativeapp.ui.onboarding.Attribution.changed.collectAsState()
    LaunchedEffect(signedIn, setupChecked, setupActive, attrVersion) {
        if (!signedIn || !setupChecked || setupActive) return@LaunchedEffect
        chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingInvite()?.let { chat.cipherline.nativeapp.ui.ChatNav.invite.value = it }
    }
    // "Go to Server" on an invite card: leave the thread, land on that server in the Servers tab.
    val goServer by chat.cipherline.nativeapp.ui.ChatNav.openServer.collectAsState()
    LaunchedEffect(goServer) {
        val id = goServer ?: return@LaunchedEffect
        chat.cipherline.nativeapp.ui.ChatNav.openServer.value = null
        chat.cipherline.nativeapp.ui.ChatNav.invite.value = null
        runCatching { core.engine.setSetting("servers.last_selected", id) }
        chat.cipherline.nativeapp.ui.ChatNav.selectServer.value = id
        settings = false; open = null; openChannel = null
        pager.scrollToPage(chat.cipherline.nativeapp.design.NavPages.indexOfFirst { it.id == "servers" }.coerceAtLeast(0))
    }
    // Sharing INTO Cipherline is its own activity now (share/ShareActivity.kt): it never takes over this navigation.
    // Answer from the ringing notification (queued by the trampoline): accepted only once unlocked, and only if that call is still ringing.
    val answerId by chat.cipherline.nativeapp.core.PendingActions.answer.collectAsState()
    LaunchedEffect(answerId, signedIn, lockUp) {
        val id = answerId ?: return@LaunchedEffect
        if (!signedIn || lockUp) return@LaunchedEffect
        chat.cipherline.nativeapp.core.PendingActions.answer.value = null
        val call = withContext(Dispatchers.IO) { runCatching { core.engine.incomingCalls().firstOrNull { it.callId == id } }.getOrNull() } ?: return@LaunchedEffect
        chat.cipherline.nativeapp.calls.CallPermission.then(false) { chat.cipherline.nativeapp.calls.CallManager.accept(call, call.callerName ?: "Call") }
    }
    val inviteCode by chat.cipherline.nativeapp.ui.ChatNav.invite.collectAsState()
    val c = open
    val profileFor by chat.cipherline.nativeapp.ui.ProfileNav.userId.collectAsState()
    // The history offer after sign-in: starts the own-device LAN transfer (near/HistoryOffer.kt). The retired server-relayed
    // history request has no prompt here any more (the core ignores its events).
    var historyOffer by remember { mutableStateOf(false) }
    var backupOffer by remember { mutableStateOf(false) }
    LaunchedEffect(signedIn) {
        if (!signedIn) return@LaunchedEffect
        // Off the UI thread: each of these takes the store lock, which a first sync holds for long stretches.
        historyOffer = runCatching { core.engine.historyPromptNeeded() }.getOrDefault(false)
        backupOffer = runCatching { withContext(Dispatchers.IO) { core.engine.backupOfferNeeded() } }.getOrDefault(false)
    }
    // Every full-screen page is a layer of this stack (slide in / swipe back; design/PageStack.kt).
    val stack = chat.cipherline.nativeapp.design.rememberPageStack()
    androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalPageStack provides stack) {
    chat.cipherline.nativeapp.ui.ClientGateHost(signedIn) {
    androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize()) {
    var qrSignIn by remember { mutableStateOf(false) }
    var awaitsApproval by remember(signedIn) { mutableStateOf(signedIn && (core.engine.deviceAwaitsApproval() || forcePending)) }
    var nearClassic by remember { mutableStateOf(false) }
    var nearCreate by remember { mutableStateOf(false) }
    // Recovery (flag NEAR_SIGNIN): "Use recovery" opens flow H; a recovery the core is in the middle of (a wait that survived a restart, its end) keeps it on screen.
    var nearRecovery by remember { mutableStateOf(false) }
    val recoveryPhase = if (chat.cipherline.nativeapp.near.Near.enabled) chat.cipherline.nativeapp.near.Recovery.state.collectAsState().value.phase else "idle"
    if (!signedIn && chat.cipherline.nativeapp.near.Near.enabled && !nearClassic && (nearRecovery || chat.cipherline.nativeapp.near.Recovery.owns(recoveryPhase))) {
        chat.cipherline.nativeapp.near.NearRecoveryFlow(onBack = { nearRecovery = false; endedNotice = null }, onSignedIn = { nearRecovery = false; endedNotice = null; signedIn = true }, onClassic = { nearRecovery = false; nearClassic = true })
    } else if (!signedIn) {
        // Proximity sign-in (flag NEAR_SIGNIN, default off): the camera-first screen replaces the password sign-in; sign-up falls through to today's screens.
        if (chat.cipherline.nativeapp.near.Near.enabled && !nearClassic && endedNotice == null)
            chat.cipherline.nativeapp.near.NearNewDeviceFlow(onCreate = { nearCreate = true; nearClassic = true }, onRecovery = { nearRecovery = true }) { endedNotice = null; signedIn = true }
        else chat.cipherline.nativeapp.ui.auth.AuthFlow(endedNotice, onQr = { qrSignIn = true }, startAtRegister = nearCreate) { endedNotice = null; signedIn = true }
        if (qrSignIn) chat.cipherline.nativeapp.ui.QrSignInScreen(onSignedIn = { qrSignIn = false; endedNotice = null; signedIn = true }, onBack = { qrSignIn = false })
    } else if (awaitsApproval && chat.cipherline.nativeapp.near.Near.enabled && !forcePending) {
        // Flag on: a waiting device (a recovery wait, or an ordinary request) is flow H's wait screen.
        chat.cipherline.nativeapp.near.NearRecoveryFlow(onBack = { scope0.launch { runCatching { core.engine.signOut() } } }, onSignedIn = { awaitsApproval = false }, onClassic = {})
    } else if (awaitsApproval) {
        chat.cipherline.nativeapp.ui.DeviceApprovalPendingScreen(forced = forcePending, onApproved = { awaitsApproval = false }, onSignOut = { scope0.launch { runCatching { core.engine.signOut() } } })
    } else {
        // The minimised call card sits under the status bar: the pages start below it instead of
        // under it (their own status-bar padding is consumed here so it is not counted twice).
        val callState by chat.cipherline.nativeapp.calls.CallManager.state.collectAsState()
        val callMin by chat.cipherline.nativeapp.calls.CallManager.minimized.collectAsState()
        val barShown = callState is chat.cipherline.nativeapp.calls.CallManager.State.InCall && callMin
        val barInset = if (barShown) androidx.compose.ui.Modifier
            .windowInsetsPadding(androidx.compose.foundation.layout.WindowInsets.statusBars)
            .padding(top = chat.cipherline.nativeapp.calls.IN_CALL_BAR_HEIGHT)
            .consumeWindowInsets(androidx.compose.foundation.layout.WindowInsets.statusBars) else androidx.compose.ui.Modifier
        // ui-3 #9: status-bar icons follow what is behind them (design/StatusBarTone.kt).
        // call-popups-dark: light icons while a call PAGE covers the app (ring, securing, call page: a dark island) — under a
        // light theme they were dark-on-dark; with the call minimised the status bar shows the themed page (the bar sits
        // below it), so the theme decides (they were white-on-cream).
        val callCovers = callState !is chat.cipherline.nativeapp.calls.CallManager.State.Idle && !barShown
        chat.cipherline.nativeapp.design.StatusBarTone.Apply(forceLight = callCovers)
        chat.cipherline.nativeapp.ui.MemberCardNav.Host()   // ui-3 #12: hold a person in a server → member card / roles
        androidx.compose.foundation.layout.Box(androidx.compose.ui.Modifier.fillMaxSize().then(barInset)) {
        chat.cipherline.nativeapp.design.PageStackHost(stack) {
            chat.cipherline.nativeapp.ui.HomeScreen(pager, onOpenChannel = { s, c -> if (c.kind == "text") { chat.cipherline.nativeapp.ui.ThreadPrefetch.warm(c.channelId, s.serverId); openChannel = s to c } else chat.cipherline.nativeapp.ui.ServerCallNav.open(s.serverId, c) }, onOpenSettings = { settings = true }) { chat.cipherline.nativeapp.ui.ThreadPrefetch.warm(it.id); open = it }
        }
        }
        chat.cipherline.nativeapp.design.PushPage(settings, onBack = { settings = false; chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = null }) {
            chat.cipherline.nativeapp.ui.SettingsScreen { settings = false; chat.cipherline.nativeapp.ui.onboarding.SettingsNav.pane.value = null }
        }
        chat.cipherline.nativeapp.design.PushPage(openChannel, onBack = { channelBack() }) { (s, ch) ->
            androidx.compose.runtime.key(ch.channelId) { chat.cipherline.nativeapp.ui.ChannelScreen(s, ch) { channelBack() } }
        }
        chat.cipherline.nativeapp.design.PushPage(c, onBack = { open = null }) { conv ->
            androidx.compose.runtime.key(conv.id) { chat.cipherline.nativeapp.ui.ThreadScreen(conv) { open = null } }
        }
    }
    // Device trust: QR pages from Settings, the own-device alarm, approval + stale prompts.
    if (signedIn && !awaitsApproval && !lockUp) chat.cipherline.nativeapp.ui.DeviceTrustHost()
    if (signedIn && !awaitsApproval && !lockUp) chat.cipherline.nativeapp.near.NearHost()
    chat.cipherline.nativeapp.near.NearDialogsHost()
    // The first-run storage question comes first; the history / backup offers wait for it (never two modals at once).
    val storageQuestionOpen by chat.cipherline.nativeapp.ui.DeviceSetupGate.pending.collectAsState()
    // Flag NEAR_SIGNIN: a device still waiting for approval (recovery wait) gets none of the first-run sheets until it is in.
    val nearWaiting = chat.cipherline.nativeapp.near.Near.enabled && awaitsApproval
    when (chat.cipherline.nativeapp.ui.FirstRunOffers.sheet(signedIn, lockUp, storageQuestionOpen, nearWaiting, historyOffer, backupOffer && core.engine.backupOfferNeeded())) {
        chat.cipherline.nativeapp.ui.FirstRunOffers.Sheet.History -> chat.cipherline.nativeapp.near.HistoryOfferSheet { historyOffer = false }
        chat.cipherline.nativeapp.ui.FirstRunOffers.Sheet.Backup -> chat.cipherline.nativeapp.ui.BackupOfferSheet { backupOffer = false }
        chat.cipherline.nativeapp.ui.FirstRunOffers.Sheet.None -> {}
    }
    // Calls: incoming ring, "Securing call…", the call page — over everything.
    // Channel flows: the one app-wide snackbar (Undo / Create another), above pages.
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.FlowSnackHost()
    if (signedIn && !lockUp && !awaitsApproval) chat.cipherline.nativeapp.ui.ThemeLinkHost()   // app themes: a theme link opened from outside
    if (signedIn) androidx.compose.runtime.CompositionLocalProvider(chat.cipherline.nativeapp.design.LocalClIsland provides true) { chat.cipherline.nativeapp.calls.CallOverlay() }   // app themes: the call stage stays Dark
    // Auto-Away (presence:idle) and the Screen Lock screen, over everything.
    if (signedIn) chat.cipherline.nativeapp.ui.PresenceIdleHost()
    if (signedIn) chat.cipherline.nativeapp.ui.PublicAvatarSyncHost()
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.HighFiveHost()
    if (accountDeleted && !lockUp) chat.cipherline.nativeapp.ui.AccountDeletedDialog()
    if (signedIn && !lockUp && !nearWaiting) chat.cipherline.nativeapp.ui.DeviceStorageSetupHost()
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.CrashPromptHost()
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.ReviewPromptHost() // rate-the-app: "Enjoying Cipherline?" after a good moment (core decides when)
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.BetaDiagnosticsHost() // diagnostics lane: closed-beta reports + post-call rating card
    if (signedIn && !lockUp) chat.cipherline.nativeapp.calls.CallWaitingBanner()
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.InAppBannerHost()
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.ExplicitUnavailableNotice() // explicit images: the one-time "isn't working on this device" notice
    if (signedIn && !lockUp) chat.cipherline.nativeapp.ui.DiscordNoticeHost() // discord-claims: "your Discord link was moved" + the claim notices
    if (signedIn && !lockUp) chat.cipherline.nativeapp.calls.CallRejoinBanner() // calls-os hook: crash/kill/drop "Rejoin call?"
    chat.cipherline.nativeapp.calls.PipOverlay() // calls-os hook: what the Picture-in-Picture window shows
    // First-week nudges (above the nav pill).
    if (signedIn && setupChecked && !lockUp) chat.cipherline.nativeapp.ui.onboarding.NudgeHost(
        onOpenChat = { conv -> settings = false; openChannel = null; open = conv },
        onOpenInvite = { chat.cipherline.nativeapp.ui.ChatNav.invite.value = it },
        onFriends = { settings = false; open = null; openChannel = null; rootScope.launch { pager.scrollToPage(chat.cipherline.nativeapp.design.NavPages.indexOfFirst { it.id == "friends" }.coerceAtLeast(0)) } },
    )
    if (!lockUp) chat.cipherline.nativeapp.ui.LeavingCipherlineHost()
    if (signedIn && !lockUp && !setupActive) inviteCode?.let { code -> chat.cipherline.nativeapp.ui.InviteDialog(code) {
        // Answered (joined or declined): a carried invite is used up.
        if (chat.cipherline.nativeapp.ui.onboarding.Attribution.pendingInvite() == code) chat.cipherline.nativeapp.ui.onboarding.Attribution.clearInvite()
        chat.cipherline.nativeapp.ui.ChatNav.invite.value = null
    } }
    // The first-run setup, over the app (desktop OnboardingHost over the Dashboard).
    if (signedIn && !lockUp && !setupChecked) chat.cipherline.nativeapp.ui.onboarding.OnboardingHost { setupChecked = true }
    // The safety-number page (SafetyNav.open from the thread shield / banner, chat info, a profile).
    val safetyFor by chat.cipherline.nativeapp.ui.SafetyNav.target.collectAsState()
    if (signedIn) chat.cipherline.nativeapp.design.PushPage(safetyFor, onBack = { chat.cipherline.nativeapp.ui.SafetyNav.target.value = null }) { t ->
        androidx.compose.runtime.key(t.userId) { chat.cipherline.nativeapp.ui.SafetyNumberScreen(t.userId, t.name, onBack = { chat.cipherline.nativeapp.ui.SafetyNav.target.value = null }) }
    }
    // Anyone's profile, over whatever is on screen (ProfileNav.open from a row, mention, sheet…).
    if (signedIn) chat.cipherline.nativeapp.design.PushPage(profileFor, onBack = { chat.cipherline.nativeapp.ui.ProfileNav.userId.value = null }) { id ->
        androidx.compose.runtime.key(id) {
            chat.cipherline.nativeapp.ui.ProfileScreen(id, onClose = { chat.cipherline.nativeapp.ui.ProfileNav.userId.value = null }, onEditOwn = {
                chat.cipherline.nativeapp.ui.ProfileNav.userId.value = null; open = null; openChannel = null; settings = true
            })
        }
    }
    // Last, so nothing draws over it: the Screen Lock screen.
    if (signedIn) chat.cipherline.nativeapp.ui.ScreenLockHost()
    }
    }
    }
}
