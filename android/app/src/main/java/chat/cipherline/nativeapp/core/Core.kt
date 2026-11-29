package chat.cipherline.nativeapp.core

import android.content.Context
import android.os.Build
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.cl_ffi.ClEngine
import uniffi.cl_ffi.ClEngineInterface
import uniffi.cl_ffi.EngineEventFfi
import uniffi.cl_ffi.EngineListener
import uniffi.cl_ffi.EngineSettings
import uniffi.cl_ffi.HostOverride

/**
 * Where the API is: the dev box (emulator, 10.0.2.2) by default, api.cipherline.chat in a
 * `CL_ENV=prod` build (app/build.gradle.kts). Attestation and pinning come with the store builds.
 */
object ApiEnv {
    const val BASE = chat.cipherline.nativeapp.BuildConfig.API_BASE
    const val WS = chat.cipherline.nativeapp.BuildConfig.WS_URL
    /** Sent as X-Cipherline-Version; must satisfy the API's version floors. */
    const val APP_VERSION = chat.cipherline.nativeapp.BuildConfig.APP_VERSION

    /**
     * DEV: presigned media URLs name https://media.cipherline.chat, which the dev box's Caddy
     * serves under its own local CA. These builds route that host to the dev box and trust the
     * CA in `src/devstack/assets/dev-roots.pem` (added in app/build.gradle.kts). Phase 6 deletes both
     * together with these dev endpoints.
     */
    val MEDIA_OVERRIDES = listOf(HostOverride("media.cipherline.chat", chat.cipherline.nativeapp.BuildConfig.DEV_HOST))
    fun devRoots(context: Context): String? =
        runCatching { context.assets.open("dev-roots.pem").bufferedReader().readText() }.getOrNull()
}

/** One engine per process; screens observe its events. */
/**
 * The OS's answer to "may this app use the network right now?" from what `ConnectivityManager` said: no active network (null for a UID the OS
 * blocks) is a definite NO; an active network whose capabilities exclude INTERNET is a NO; unreadable capabilities (null) are "unknown".
 */
internal fun networkUsable(hasActiveNetwork: Boolean, hasInternetCapability: Boolean?): Boolean? = when {
    !hasActiveNetwork -> false
    hasInternetCapability == null -> null
    else -> hasInternetCapability
}

/** What the event bus does with a socket-state event (battery-3): shown to the screens only while the app is on screen. */
internal enum class ConnGate { Pass, HoldOpen, Drop }

internal fun connectionGate(uiStarted: Boolean, state: String): ConnGate = when {
    uiStarted -> ConnGate.Pass
    // offline-banner: the judge announces an outage once; dropping it off screen left the header saying "connected" over a really offline phone.
    state.startsWith("Reconnecting") -> ConnGate.Pass
    state.startsWith("Open") -> ConnGate.HoldOpen
    else -> ConnGate.Drop
}

object Core {
    lateinit var engine: ClEngineInterface
        private set

    /**
     * DEV-STACK builds only (ClLog is a no-op elsewhere), `adb shell setprop log.tag.CLDEMO DEBUG` before launch: open a SEPARATE demo database
     * (`core-demo.db`, never the account's) seeded with `dev_seed_bulk` (the same call the iPhone's `-demo -bulk` uses) and show Home over it
     * without signing in. Speed-round measurement only: it needs no server, so before / after runs see identical data.
     */
    val demo: Boolean get() = ClLog.isLoggable("CLDEMO", ClLog.DEBUG)

    /** False while the first-launch RN import is still running (the engine opens after it). */
    val isOpen: Boolean get() = ::engine.isInitialized
    private val _events = MutableSharedFlow<EngineEventFfi>(extraBufferCapacity = 64)
    val events: SharedFlow<EngineEventFfi> = _events
    private val _connection = MutableStateFlow("Stopped")
    val connection: StateFlow<String> = _connection

    /** Synchronized: a push can open the engine on FCM's thread while the activity starts. */
    @Synchronized
    fun open(context: Context) {
        if (::engine.isInitialized) return
        // Decrypted copies made for the clipboard never outlive the process that made them.
        context.cacheDir.resolve("shared").deleteRecursively()
        // Plaintext copies of files another app shared to us (share/ShareController): a killed process leaves them (security review S-5).
        context.filesDir.resolve("share-in").deleteRecursively()
        // Camera shots live in their own folder: the camera app often kills this process while it is open, and the restart
        // must not delete the photo that was just taken. Only stale ones go.
        runCatching { chat.cipherline.nativeapp.ui.CameraCapture.sweep(context.cacheDir) }
        // security-3 L-11: and a decrypted PDF the renderer was handed when the process died before it unlinked it (ui/Attachments.kt renderPdf).
        context.cacheDir.listFiles { f -> f.name.startsWith("pdf-") && f.name.endsWith(".tmp") }?.forEach { it.delete() }
        val key = KeyVault.databaseKey(context)
        // Phase 6: take over the React Native app's account/history BEFORE the engine opens the database.
        runCatching { RnMigration.runIfNeeded(context, key) }
        // Debug A/B switch for scripts/dev/ro-db-bench.sh: `setprop log.tag.CLNOPOOL DEBUG` puts every
        // UI read back on the writer connection (the pre-read-pool behaviour). Off in normal use.
        if (chat.cipherline.nativeapp.core.ClLog.isLoggable("CLNOPOOL", chat.cipherline.nativeapp.core.ClLog.DEBUG)) {
            runCatching { android.system.Os.setenv("CL_DISABLE_READ_POOL", "1", true) }
        }
        val opened: ClEngineInterface = ClEngine.open(
            EngineSettings(
                dbPath = context.filesDir.resolve(if (demo) "core-demo.db" else "core.db").absolutePath,
                dbKey = key,
                apiBaseUrl = ApiEnv.BASE,
                wsUrl = ApiEnv.WS,
                appVersion = ApiEnv.APP_VERSION,
                platform = "android",
                deviceName = "${Build.MANUFACTURER} ${Build.MODEL}".trim(),
                attestSecret = chat.cipherline.nativeapp.BuildConfig.ATTEST_SECRET.ifEmpty { null },
                extraRootsPem = ApiEnv.devRoots(context),
                mediaDir = context.filesDir.resolve("media").absolutePath,
                resolveOverrides = if (ApiEnv.devRoots(context) != null) ApiEnv.MEDIA_OVERRIDES else emptyList(),
            ),
        )
        engine = if (chat.cipherline.nativeapp.ui.PerfWatch.calls) chat.cipherline.nativeapp.ui.PerfWatch.traceCalls(opened, ClEngineInterface::class.java) else opened
        key.fill(0)
        if (demo) runCatching { if (opened.conversations().none { it.id == "demo-dm" }) opened.devSeedBulk("demo-dm", 120u, 40u, 1500u) }
        // `setprop log.tag.CLDEMOSRV DEBUG` as well: two 60-channel servers (dev_seed_server; the server pane's batched open is measured on them).
        if (demo && ClLog.isLoggable("CLDEMOSRV", ClLog.DEBUG)) runCatching { opened.devSeedServer("s1", 60u); opened.devSeedServer("s2", 60u) }
        if (demo && chat.cipherline.nativeapp.BuildConfig.IS_DEV && ClLog.isLoggable("CLDEMOMEDIA", ClLog.DEBUG)) chat.cipherline.nativeapp.DevHooks.seedMedia(opened)   // real encrypted photos / avatars / server icon (dev stack only)
        // Link previews built on this phone: the build gate (BuildConfig.LINK_PREVIEWS: on in every build since the owner approved it on 2026-11-27; off only in a build made with CL_LINK_PREVIEWS=0).
        engine.linkPreviewsSetBuildEnabled(chat.cipherline.nativeapp.BuildConfig.LINK_PREVIEWS)
        engine.setListener(object : EngineListener {
            override fun onEvent(event: EngineEventFfi) {
                if (event is EngineEventFfi.Connection) { if (connectionGate(uiStarted, event.state) != ConnGate.Drop) _connection.value = event.state; chat.cipherline.nativeapp.core.ClLog.i("CLCONN", "ui=${event.state.substringBefore(" {")}") }   // battery-3: a Paused / Connecting seen only off screen never reaches the header
                if (event is EngineEventFfi.Diagnostic && (event.text.startsWith("conn:") || event.text.startsWith("Socket") || event.text.startsWith("Dial") || event.text.startsWith("Closed") || event.text.startsWith("No presence") || event.text.startsWith("Foreground"))) chat.cipherline.nativeapp.core.ClLog.i("CLCONN", event.text)
                chat.cipherline.nativeapp.ui.PerfWatch.event(event)
                if (event is EngineEventFfi.SessionEnded) forgetMe()
                // battery-3: a socket state change while nobody is looking must not wake the screens' "connected again" reactions (client
                // status, announcements, billing, status, level: each is an HTTP request). The state itself is already in `connection`.
                // An `Open` that happened meanwhile is replayed once when the app comes back (`releaseHeldConnection`).
                if (event is EngineEventFfi.Connection) {
                    when (connectionGate(uiStarted, event.state)) {
                        ConnGate.Pass -> { heldOpen = null }
                        ConnGate.HoldOpen -> { heldOpen = event; return }
                        ConnGate.Drop -> { heldOpen = null; return }
                    }
                }
                _events.tryEmit(event)
            }
        })
        // battery-3: the gateway asks this right before a BACKGROUND redial. `activeNetwork` is null while the OS blocks the app's network
        // (Doze / background restriction), and every dial then hangs the full 12 s connect timeout. A synchronous read, so no callback is
        // registered in the background (battery-2). A failure to read answers "unknown" (dial as usual). Foreground, calls and push wakes never ask.
        val probeCm = context.applicationContext.getSystemService(android.net.ConnectivityManager::class.java)
        engine.setNetworkProbe(object : uniffi.cl_ffi.NetworkProbe {
            override fun usable(): Boolean? = runCatching {
                if (probeCm == null) null else {
                    val net = probeCm.activeNetwork
                    networkUsable(net != null, net?.let { probeCm.getNetworkCapabilities(it) }?.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_INTERNET))
                }
            }.getOrNull()
        })
        // On screen already (the activity started before the engine opened)? Watch now; otherwise `onStart` does it.
        if (chat.cipherline.nativeapp.core.Push.foreground) watchNetwork(context, true)
    }

    /** True from the activity's onStart to its onStop. Set before the engine is open too, so an early start is not mistaken for background. */
    @Volatile var uiStarted = false
    @Volatile private var heldOpen: EngineEventFfi.Connection? = null

    /** The app is on screen again: tell the screens about an `Open` that happened while it was not (once). */
    fun releaseHeldConnection() {
        val e = heldOpen ?: return
        heldOpen = null
        _events.tryEmit(e)
    }

    private var netCb: android.net.ConnectivityManager.NetworkCallback? = null

    /**
     * A network that comes back (or switches wifi <-> mobile) is the moment a dead socket should be replaced AT ONCE: without this the
     * gateway only retried on its own back-off (up to 30 s, longer after a run of failed lookups) or when the activity next started, so
     * messages sent during the gap stayed unseen for that long. `nudge()` resets the back-off, redials, and starts the delivery pass
     * (core `delivery_reconcile`). Foreground only: a backgrounded phone is woken by push, not by a socket (the gateway's own policy).
     *
     * battery-2: the callback is registered ONLY while the app is on screen (and during a call). A default-network callback is invoked on
     * EVERY capability change, signal-strength / link-bandwidth updates included, and each invocation wakes a backgrounded process; the
     * verdict it feeds only drives the "offline" banner, which nobody is looking at. `watchNetwork(true)` on start re-registers and seeds
     * the verdict at once (the callback delivers the current network immediately, and the capabilities are read below), so the banner and
     * the judge are exactly as fresh as before when the app comes back.
     */
    @Synchronized
    fun watchNetwork(context: Context, on: Boolean) {
        if (!on) {
            netCb?.let { cb -> runCatching { context.applicationContext.getSystemService(android.net.ConnectivityManager::class.java).unregisterNetworkCallback(cb) } }
            netCb = null
            return
        }
        if (netCb != null) return
        runCatching {
            val cm = context.applicationContext.getSystemService(android.net.ConnectivityManager::class.java)
            var lastValidated = false
            // The OS's verdict goes to the core's connection judge (cl-sync conn_judge): the app may say "offline" only when the
            // socket has been down for 4.5 s AND this says the network is not validated (or the redials keep failing).
            fun verdict(ok: Boolean) { runCatching { if (isOpen) engine.osNetwork(ok) } }
            val cb = object : android.net.ConnectivityManager.NetworkCallback() {
                override fun onCapabilitiesChanged(network: android.net.Network, caps: android.net.NetworkCapabilities) {
                    val ok = caps.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                    // Only a CHANGE of the verdict goes to the core (the callback fires for every signal-strength tick).
                    if (ok != lastValidated || !seeded) { seeded = true; verdict(ok) }
                    if (ok && !lastValidated) nudgeIfForeground()
                    lastValidated = ok
                }
                override fun onAvailable(network: android.net.Network) { nudgeIfForeground() }
                override fun onLost(network: android.net.Network) { lastValidated = false; seeded = true; verdict(false) }
                private var seeded = false
            }
            cm.registerDefaultNetworkCallback(cb)
            netCb = cb
            runCatching {
                val caps = cm.getNetworkCapabilities(cm.activeNetwork)
                verdict(caps?.hasCapability(android.net.NetworkCapabilities.NET_CAPABILITY_VALIDATED) == true)
            }
        }
    }

    private fun nudgeIfForeground() {
        if (!chat.cipherline.nativeapp.core.Push.foreground) return
        runCatching { if (engine.isSignedIn()) engine.nudge() }
    }

    @Volatile private var meCache: String? = null

    /**
     * This account's user id, cached: it is read from composition and from event collectors on the UI thread many times a
     * second (`Core.me` there was an FFI call + a database read each time). Only a non-null id is cached;
     * it is dropped when the session ends (sign-out, revoked device, account switch), so the next account never sees it.
     */
    val me: String?
        get() = meCache ?: engine.userId()?.also { meCache = it }

    fun forgetMe() { meCache = null }

    /** Idempotent in the engine: a sign-out stops the gateway, so the NEXT sign-in must start it again (a once-only flag here left a re-signed-in app without a socket or any sync until a relaunch). */
    fun start() {
        engine.start()
    }
}
