package chat.cipherline.nativeapp.near

import android.app.Activity
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import chat.cipherline.nativeapp.BuildConfig
import chat.cipherline.nativeapp.core.Core
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.cl_ffi.BioOutcomeFfi
import uniffi.cl_ffi.ClEngineInterface
import uniffi.cl_ffi.NearCapsFfi
import uniffi.cl_ffi.NearListener
import uniffi.cl_ffi.NearStateFfi
import java.lang.ref.WeakReference

/** What starts a session; [bluetooth] = the Bluetooth proof may be tried, so the permission is asked first (UX spec D). */
sealed class NearStart(val bluetooth: Boolean) {
    data class ShowCode(val typed: Boolean) : NearStart(true)
    data class ScanInvite(val qr: String) : NearStart(true)
    data class ApproveScan(val qr: String) : NearStart(true)
    data class ApproveTyped(val text: String) : NearStart(true)
    data object ShowInvite : NearStart(true)
    data class OwnRequest(val deviceId: String) : NearStart(false)
}

/** One pending session start waiting on the "Let Cipherline find your other device" pre-prompt. */
class PrePrompt(val start: NearStart, val onError: (String) -> Unit)

/**
 * The Android side of the own-device LAN history transfer (always on: the only way history moves between this account's devices) and of
 * proximity sign-in ([enabled], BuildConfig.NEAR_SIGNIN, default off). Owns the core's single session state for the UI and the platform hooks.
 */
object Near {
    /** The whole proximity sign-in build (BuildConfig.NEAR_SIGNIN): sign-in screens, passkeys, recovery, Bluetooth. */
    val enabled: Boolean get() = BuildConfig.NEAR_SIGNIN
    private val main = Handler(Looper.getMainLooper())
    private var platform: AndroidNearPlatform? = null
    private var act: WeakReference<Activity>? = null
    private var inited = false

    /** The core's session state (an idle placeholder before [init] or with the flag off). */
    val state = MutableStateFlow(idle())
    fun idle() = NearStateFfi(phase = "idle", role = "none", rev = 0uL, code = null, peerLabel = null, peerPlatform = null, checking = null, hint = null, proven = null, offer = null,
        biometricPending = false, identity = null, transfer = null, refusal = null, bleCause = null, lanCause = null, partial = null, failure = null, message = null, doneMessages = null, doneConversations = null, doneNoHistory = null)

    /** True while the system Bluetooth permission dialog is up (the core is told `Unknown` meanwhile). */
    @Volatile var btPromptPending = false
    /** Set once the person has answered the permission (granted or not): never asked twice in a process; a permanent denial goes through Settings. */
    @Volatile var btAsked = false
    val prePrompt = MutableStateFlow<PrePrompt?>(null)
    /** The Add a device page is on screen (so no incoming banner), and requests to open that page / the transfer picker from a banner or Settings. */
    val pageOpen = MutableStateFlow(false)
    /** The device this phone asked for its history (the picker sets it): the core only knows it as "Your other device". */
    @Volatile var ownTarget: String? = null
    /** Its device id (xfer-bg: the picker is rebuilt after the app lock or an activity recreation and must still show the wait for it). */
    @Volatile var ownTargetId: String? = null
    /** DEV builds only, set by the gallery or by the marker file `files/near_nosecure` (live screenshots): skip FLAG_SECURE so screenshots work. */
    @Volatile var noSecure = false
    private val answered = HashSet<String>()

    fun engine(): ClEngineInterface? = if (Core.isOpen) Core.engine else null
    fun activity(): Activity? = act?.get()
    fun attach(a: Activity) { act = WeakReference(a) }
    fun detach(a: Activity) { if (act?.get() === a) act = null }
    /** The app left the screen: Bluetooth is foreground-only. */
    fun onBackground() { platform?.stopAllBle() }

    fun deviceLabel(): String = "${Build.MANUFACTURER} ${Build.MODEL}".trim()

    @Synchronized
    fun init(context: Context) {
        if (inited || !Core.isOpen) return
        inited = true
        val app = context.applicationContext
        if (BuildConfig.IS_DEV && app.filesDir.resolve("near_nosecure").exists()) noSecure = true
        val p = AndroidNearPlatform(app).also { platform = it }
        val e = Core.engine
        // Bluetooth is only tried on Android 12+ (Nearby devices); hardware absence is reported through ble_adapter() (Unsupported) so the rows stay honest.
        val ble = enabled && Build.VERSION.SDK_INT >= 31
        val caps = NearCapsFfi(phone = true, os = "android", bleAdv = ble, bleScan = ble, lanListen = lanListens(app), lanDial = true, concurrent = false)
        val work = app.filesDir.resolve("near").absolutePath
        // Without NEAR_SIGNIN (the release build): the core neither binds the device session (the prod server has no v14) nor starts a sign-in.
        if (enabled) e.nearConfigure(p, caps, work) else e.nearConfigureTransferOnly(p, caps, work)
        e.nearSetListener(object : NearListener { override fun onState(state: NearStateFfi) { val nstate = state; main.post { Near.state.value = nstate; if (!isLive(nstate.phase)) p.stopAllBle(); noteLocalNetwork(nstate); TransferService.follow(app, nstate) } } })
        state.value = e.nearState()
        reportLocalNetwork(app, lanWorked = false)
        if (enabled) Recovery.attach()   // passkey / recovery (near-android-3): hydrate a recovery wait that survived a restart
    }

    /**
     * DEV builds only (compile-time dead code elsewhere): a marker file `files/near_nolisten` makes this device say it cannot accept a local-network
     * connection, so the core picks the PEER as the listener. Emulators sit behind QEMU NAT, where a peer on the host cannot dial in; with this the
     * emulator always dials out (the same direction a real phone can use on any Wi-Fi). Used by the farm test harness only.
     */
    private fun lanListens(app: Context): Boolean = !(BuildConfig.IS_DEV && app.filesDir.resolve("near_nolisten").exists())

    // ── local network (core FFI `near_set_local_network`) ──
    private var lanReported: String? = null
    /** Tell the core what Android knows about local-network access; only when it actually knows (see [localNetworkReport]). Re-sent only on change. */
    fun reportLocalNetwork(ctx: Context, lanWorked: Boolean) {
        val granted = Build.VERSION.SDK_INT < 37 || ctx.checkSelfPermission("android.permission.ACCESS_LOCAL_NETWORK") == android.content.pm.PackageManager.PERMISSION_GRANTED
        val r = localNetworkReport(Build.VERSION.SDK_INT, ctx.applicationInfo.targetSdkVersion, granted, lanWorked) ?: return
        if (r == lanReported) return
        lanReported = r
        runCatching { engine()?.nearSetLocalNetwork(r) }
    }
    /** A local-network proof (or the transfer on top of it) has worked: the permission, the firewall and the network are all fine. */
    private fun noteLocalNetwork(s: NearStateFfi) {
        if (s.proven == "wifi" || (s.transfer != null && s.proven != null)) activity()?.let { reportLocalNetwork(it, lanWorked = true) }
    }

    // ── starting ──
    fun start(s: NearStart, onError: (String) -> Unit = {}) {
        val p = platform ?: return
        if (s.bluetooth) {
            // Asked before (this install): the first-use explainer is not shown again; a refusal is the permission pop-up's (NearNeeds).
            val need = needsBluetoothPrePrompt(Build.VERSION.SDK_INT, p.hasAdapter(), p.hasBleRuntime(), p.hasBleRuntime(), btAsked || activity()?.let { NearNeeds.askedBefore(it) } == true)
            if (need) { prePrompt.value = PrePrompt(s, onError); return }
        }
        run(s, onError)
    }
    fun run(s: NearStart, onError: (String) -> Unit) {
        val e = engine() ?: return
        if (s.bluetooth) activity()?.let { NearNeeds.onSessionStart(it) }
        try {
            when (s) {
                is NearStart.ShowCode -> e.nearShowCode(s.typed)
                is NearStart.ScanInvite -> e.nearScanInvite(s.qr)
                is NearStart.ApproveScan -> e.nearApproveScan(s.qr)
                is NearStart.ApproveTyped -> e.nearApproveTyped(s.text)
                NearStart.ShowInvite -> e.nearShowInvite()
                is NearStart.OwnRequest -> e.nearOwnRequest(s.deviceId)
            }
        } catch (ex: Exception) { onError((ex as? uniffi.cl_ffi.ClException)?.message ?: "Something went wrong. Try again.") }
    }
    /** The pre-prompt was answered (the system dialog ran, or "Not now"): carry on with the session either way. */
    fun prePromptDone() { val pp = prePrompt.value ?: return; prePrompt.value = null; btPromptPending = false; btAsked = true; run(pp.start, pp.onError) }

    // ── commands ──
    fun approve(transfer: Boolean, attachments: Boolean) { engine()?.nearApprove(transfer, attachments) }
    fun deny() { engine()?.nearDeny() }
    fun confirmIdentity() { engine()?.nearConfirmIdentity() }
    fun rejectIdentity() { engine()?.nearRejectIdentity() }
    /** Pause / resume the running transfer (contract 11.9). `false` = nothing to pause. */
    fun pause(): Boolean = runCatching { engine()?.nearPause() }.getOrNull() == true
    fun resume(): Boolean = runCatching { engine()?.nearResume() }.getOrNull() == true
    fun cancel() { engine()?.nearCancel(); platform?.stopAllBle() }
    fun gateResult(id: String, outcome: BioOutcomeFfi) { if (answered.add(id)) { if (answered.size > 64) answered.clear(); engine()?.nearBiometricResult(id, outcome) } }

    /** Test / screenshot hook: a state to render without a core session (DEV builds only). */
    fun debugState(s: NearStateFfi?) { if (BuildConfig.IS_DEV) state.value = s ?: idle() }
}

/** Pages the Near surfaces open (hosted by [NearHost]). */
object NearNav {
    val add = MutableStateFlow(false)
    /** A code scanned elsewhere (Settings' one scanner) that the Add a device page should act on. */
    @Volatile var addInitial: String? = null
    val pick = MutableStateFlow(false)
    /** Open a dialog of Settings › Security & devices from elsewhere (`setup` = authenticator app, `password` = change password). */
    val securityDialog = MutableStateFlow<String?>(null)
}

/** The other device's name for the banners: the picked device when this phone asked, else the core's label. */
fun peerName(s: NearStateFfi): String = (if (s.role == "own_receiver") Near.ownTarget else null) ?: cleanLabel(s.peerLabel).ifBlank { "your other device" }

/** For the banner slot's height decision: is any Near banner about to show? (Same rule NearBanners draws by.) */
@androidx.compose.runtime.Composable
fun bannerVisible(n: Near): Boolean = n.bannerVisibleImpl()

@androidx.compose.runtime.Composable
private fun Near.bannerVisibleImpl(): Boolean {
    val s by state.collectAsState()
    val dd by NearBannerState.doneDismissed.collectAsState()
    val note by NearBannerState.note.collectAsState()
    val page by pageOpen.collectAsState()
    if (enabled && recoveryBannerVisible()) return true
    return note != null || bannerFor(s.role, s.phase, s.transfer?.reconnecting == true, page, s.doneNoHistory, s.partial != null, dd, NearBannerState.onlyDismissed(), s.paused, (s.transfer?.bytesDone ?: 1uL).toLong(), s.transfer != null, s.failure) != null
}

/** FLAG_SECURE while a code / pairing screen is up (the existing QR screens' guard). DEV screenshot runs set [Near.noSecure] (adb screencap shows a secure window as black). */
@androidx.compose.runtime.Composable
fun NearSecure() { if (!(BuildConfig.IS_DEV && Near.noSecure)) chat.cipherline.nativeapp.ui.SecureWindowWhileShown() }
