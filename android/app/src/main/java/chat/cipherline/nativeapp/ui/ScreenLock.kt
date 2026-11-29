package chat.cipherline.nativeapp.ui

import android.app.Activity
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.os.SystemClock
import android.view.WindowManager
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import chat.cipherline.nativeapp.core.Core
import chat.cipherline.nativeapp.design.Cl
import chat.cipherline.nativeapp.design.ClButton
import chat.cipherline.nativeapp.design.ClButtonSize
import chat.cipherline.nativeapp.design.ClButtonVariant
import chat.cipherline.nativeapp.design.ClIcon
import chat.cipherline.nativeapp.design.ClIcons
import chat.cipherline.nativeapp.design.ClSelect
import chat.cipherline.nativeapp.design.ClText
import chat.cipherline.nativeapp.design.ClToggle
import chat.cipherline.nativeapp.design.ClTone
import chat.cipherline.nativeapp.design.SdCard
import chat.cipherline.nativeapp.design.SdOption
import chat.cipherline.nativeapp.design.SdRow
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.util.concurrent.Executors

// Desktop `hooks/useScreenLock.ts` + `ScreenLockSettings.tsx` + `ScreenLockOverlay.tsx`: a local PIN
// gate (4 or 6 digits) whose verifier is desktop's own format (core `screen_lock.rs`). It is a
// screen, not extra encryption. On a phone it also locks when the app has been in the background
// for the chosen time, when the screen turns off (the "lock with your screen lock" row), after
// inactivity in the foreground, hides the app-switcher preview, and can be opened with the
// fingerprint / face the device already has (the PIN stays the fallback).

/** What the persisted settings say (`cipherline_screenlock_settings`, same field names as desktop). */
data class LockSettings(
    val enabled: Boolean = false,
    /** Minutes; 0 = manual only (desktop), -1 = as soon as you leave the app (phone). */
    val timeoutMinutes: Int = 5,
    val lockOnOsLock: Boolean = true,
    val verifier: String? = null,
    val pinLength: Int = 6,
    val biometric: Boolean = false,
)

/** Launch timeline for the lock prompt: `adb shell setprop log.tag.CLLOCK DEBUG`, cold start, `logcat -s CLLOCK` (ms since the process started). */
object LockTrace {
    val on: Boolean = chat.cipherline.nativeapp.core.ClLog.isLoggable("CLLOCK", chat.cipherline.nativeapp.core.ClLog.DEBUG)
    fun mark(what: String) { if (on) chat.cipherline.nativeapp.core.ClLog.d("CLLOCK", "$what +${SystemClock.elapsedRealtime() - android.os.Process.getStartElapsedRealtime()}ms") }
}

object ScreenLock {
    private const val KEY = "screenlock.settings"

    /** Null = the stored state could not be read (L-5: that must lock, never silently disable the lock). */
    private fun load(): LockSettings? = runCatching {
        // `settingChecked` throws when the store cannot be read ("absent" is null): an unreadable store must lock, not read as "no lock" (P-03).
        val j = JSONObject(Core.engine.settingChecked(KEY) ?: return@runCatching LockSettings())
        LockSettings(
            enabled = j.optBoolean("enabled", false) && j.optJSONObject("verifier") != null,
            timeoutMinutes = j.optInt("timeoutMinutes", 5),
            lockOnOsLock = j.optBoolean("lockOnOsLock", true),
            verifier = j.optJSONObject("verifier")?.toString(),
            pinLength = j.optInt("pinLength", 6).let { if (it == 4) 4 else 6 },
            biometric = j.optBoolean("biometric", false),
        )
    }.getOrNull()

    /** The lock state could not be read this time: the app stays covered and says so (retried on every read). */
    var unreadable by mutableStateOf(false)
        private set
    private val FAILED_CLOSED = LockSettings(enabled = true, timeoutMinutes = -1, lockOnOsLock = true, verifier = null, biometric = false)

    var settings by mutableStateOf<LockSettings?>(null)
        private set
    /** Session-only: locks on launch when a PIN is set (desktop locks on mount). */
    var locked by mutableStateOf<Boolean?>(null)
        private set
    /** The lock state machine (LockLifecycle.kt: the biometric-loop fix); [locked] is its Compose mirror once loaded. */
    private val life = LockLifecycle()

    fun current(): LockSettings {
        settings?.let { return it }
        val l = load()
        if (l == null) { if (!unreadable) unreadable = true; return FAILED_CLOSED }
        if (unreadable) unreadable = false
        settings = l
        if (locked == null) { if (l.enabled) life.lock() else life.unlock(); locked = life.locked }
        return l
    }
    fun isLocked(): Boolean { val s = current(); return unreadable || (locked == true && s.enabled) }
    /** Try again to read the lock state (the "Retry" on the unreadable screen). */
    fun retryLoad() { current() }

    /** A14: the last change did not reach the store, so it was NOT applied (the screen says so). */
    var saveFailed by mutableStateOf(false)
        private set

    /** True only when the store accepted the write; the in-memory settings change only then, so a lock that did not save never reads "on". */
    private fun save(s: LockSettings): Boolean {
        val j = JSONObject().put("enabled", s.enabled).put("timeoutMinutes", s.timeoutMinutes).put("lockOnOsLock", s.lockOnOsLock).put("pinLength", s.pinLength).put("biometric", s.biometric)
        j.put("verifier", s.verifier?.let { JSONObject(it) } ?: JSONObject.NULL)
        val ok = runCatching { Core.engine.setSetting(KEY, j.toString()) }.isSuccess
        if (ok) { settings = s; saveFailed = false } else saveFailed = true
        return ok
    }

    fun update(f: (LockSettings) -> LockSettings): Boolean = save(f(current()))

    fun lockNow() { if (current().enabled && current().verifier != null) { life.lock(); locked = life.locked } }
    // Unlocking is an interaction: the lock screen is a Dialog window, whose touches never reach Activity.onUserInteraction, so without this
    // a "1 minute" timer saw a stale last-touch and re-locked the instant the PIN was accepted.
    private fun unlocked() { life.unlock(); locked = false; if (throttleState().failures != 0 || throttleState().untilElapsed != 0L) storeThrottle(ThrottleState()); lastTouch = SystemClock.elapsedRealtime() }

    // ── PIN ──
    // The attempt counter and the lockout deadline are persisted (PinThrottle), so restarting the app is not a fresh set of guesses.
    private const val THROTTLE_KEY = "screenlock.throttle"
    private var throttle by mutableStateOf<ThrottleState?>(null)
    private val gate = kotlinx.coroutines.sync.Mutex()
    private fun nowElapsed() = SystemClock.elapsedRealtime()
    private fun bootWall() = System.currentTimeMillis() - nowElapsed()
    private fun throttleState(): ThrottleState {
        throttle?.let { return it }
        // Unreadable storage reads as the most cautious state, never as "no failures".
        val raw = runCatching { PinThrottle.decode(Core.engine.settingChecked(THROTTLE_KEY)) }.getOrElse { PinThrottle.decode("unreadable") }
        val s = PinThrottle.reanchor(raw, nowElapsed(), bootWall())
        throttle = s
        if (s != raw) runCatching { Core.engine.setSetting(THROTTLE_KEY, PinThrottle.encode(s)) }
        return s
    }
    /** The in-memory counter always applies; a refused write is remembered ([throttleUnsaved]) and retried on the next change (A14). */
    var throttleUnsaved = false
        private set
    private fun storeThrottle(s: ThrottleState) { throttle = s; throttleUnsaved = runCatching { Core.engine.setSetting(THROTTLE_KEY, PinThrottle.encode(s)) }.isFailure }
    /** elapsedRealtime at which PIN entry opens again (0 = open now); the lock screen counts down to it. */
    val lockedOutUntil: Long get() = throttleState().untilElapsed

    suspend fun setPin(pin: String, length: Int) {
        val v = withContext(Dispatchers.Default) { Core.engine.pinMakeVerifier(pin) }
        if (!update { it.copy(enabled = true, verifier = v, pinLength = length) }) throw IllegalStateException("Couldn’t save your PIN. Screen Lock was not changed.")
    }

    suspend fun check(pin: String): Boolean {
        if (unreadable) return false
        val v = current().verifier ?: return true
        return withContext(Dispatchers.Default) { Core.engine.pinCheck(pin, v) }
    }

    suspend fun changePin(current: String, new: String, length: Int): Boolean {
        saveFailed = false
        if (!check(current)) return false
        return runCatching { setPin(new, length) }.isSuccess
    }

    suspend fun disable(pin: String): Boolean {
        saveFailed = false
        if (!check(pin)) return false
        // A14: a failed save leaves the lock ON (and says so) rather than showing it off while the store still has it on.
        if (!update { it.copy(enabled = false, verifier = null, biometric = false) }) return false
        Bio.deleteKey()
        unlocked(); return true
    }

    /** Try to unlock; null = success, else the message to show. */
    suspend fun unlock(pin: String): String? = gate.withLock {
        if (unreadable) return@withLock "Can’t read your lock settings."
        if (PinThrottle.remainingMs(throttleState(), nowElapsed(), bootWall()) > 0) return@withLock "Too many attempts."
        if (check(pin)) { unlocked(); return@withLock null }
        storeThrottle(PinThrottle.onFailure(throttleState(), nowElapsed(), bootWall()))
        "Wrong PIN. Try again."
    }

    fun unlockedByBiometric() = unlocked()

    /** A message for the lock screen from a prompt that ran before it was composed (biometrics changed → toggle turned off). */
    var notice by mutableStateOf<String?>(null)

    /**
     * Ask for the fingerprint / face as early as the Activity can: from `onResume`, while the first frame is still being composed,
     * not after the lock screen is up plus a fixed wait (it used to be 1.2 s of `delay`). Nothing here shows app content: the lock
     * screen covers the first composition (ScreenLockHost), and the prompt is only the system's. The result lands in [unlocked]
     * whenever it arrives. No-op unless the app is locked with biometrics on; a prompt already in flight is not doubled.
     */
    fun requestBiometric(activity: Activity) {
        val s = current()
        if (!s.enabled || locked != true || !s.biometric || !Bio.available(activity)) return
        prompt(activity)
    }

    /**
     * The lock screen's OWN prompt (MainActivity.onResume, the lock screen appearing): at most once per lock event and only while resumed
     * ([LockLifecycle]). A cancelled / failed scan is never re-asked automatically: on a phone whose biometric dialog pauses the activity, the
     * onResume after "Use PIN" used to start the next prompt, and the next, … The fingerprint key on the pad ([requestBiometric]) always asks.
     */
    fun autoBiometric(activity: Activity, resumed: Boolean) {
        val s = current()
        if (!s.enabled || unreadable || !s.biometric || locked != true) return
        if (!life.shouldAutoPrompt(Bio.available(activity), resumed, Bio.inFlight)) return
        life.autoPromptStarted()
        prompt(activity)
    }

    private fun prompt(activity: Activity) {
        Bio.prompt(activity, false, { unlockedByBiometric() }, onInvalid = { update { it.copy(biometric = false) }; notice = "Your phone’s biometrics changed, so fingerprint unlock was turned off. Use your PIN." })
    }

    /**
     * Forgot the PIN (M-1): the lock stays UP while the session is ended, and is cleared only once the core reports the account is
     * signed out ([signedOut]). A failed sign-out leaves the app locked and says so; there is no window where the unlocked app is usable.
     */
    var signingOut by mutableStateOf(false)
        private set
    var signOutError by mutableStateOf<String?>(null)
        private set
    suspend fun forgotSignOut() {
        if (signingOut) return
        signingOut = true; signOutError = null
        withContext(Dispatchers.IO) { runCatching { Core.engine.signOut() } }
        // The truth is the core's: signed out (even if the call reported an error late) or still signed in.
        if (!runCatching { Core.engine.isSignedIn() }.getOrDefault(true)) signedOut()
        else { signingOut = false; signOutError = "Couldn’t sign out. Check your connection and try again. Cipherline stays locked." }
    }
    /** The session has ended: now (and only now) the lock can go. Also called from the app root on `SessionEnded` while a forgot-PIN sign-out is running. */
    fun signedOut() { Bio.deleteKey(); update { it.copy(enabled = false, verifier = null, biometric = false) }; unlocked(); signingOut = false; signOutError = null }

    // ── Triggers ──
    private var lastTouch = SystemClock.elapsedRealtime()
    fun touch() { lastTouch = SystemClock.elapsedRealtime() }

    /** ON_STOP only: a pause (the biometric dialog, the shade) is not leaving the app. */
    fun onStop() { val s = current(); life.enteredBackground(SystemClock.elapsedRealtime(), s.enabled && s.verifier != null, s.timeoutMinutes); if (locked != null) locked = life.locked }
    /** ON_START: locks only after a real background stay of the chosen length, and consumes that stay (LockLifecycle). */
    fun onStart() {
        val s = current()
        life.becameActive(SystemClock.elapsedRealtime(), s.enabled && s.verifier != null, s.timeoutMinutes)
        if (locked != null) locked = life.locked
        if (locked != true) touch()
    }
    fun inactiveFor(): Long = SystemClock.elapsedRealtime() - lastTouch

    fun biometricAvailable(context: Context): Boolean = Bio.available(context)

    /**
     * THE way to turn fingerprint / face unlock on (Settings toggle, Settings offer, first-run offer): one real biometric match via the
     * OS prompt, then the setting is stored. [onFail] gets a message to show (blank = the user just cancelled).
     */
    fun enableBiometric(activity: Activity, onDone: () -> Unit, onFail: (String) -> Unit) {
        Bio.prompt(activity, true, { if (update { it.copy(biometric = true) }) onDone() else onFail("Couldn’t turn on biometrics.") }, onFail = onFail)
    }
}

/**
 * Fingerprint / face through the platform BiometricPrompt (API 28+; BIOMETRIC_STRONG on 30+),
 * bound to an AES Keystore key that needs a fresh biometric and is invalidated when the enrolled
 * biometrics change (the toggle then turns itself off). A prompt that fails or is cancelled just
 * leaves the PIN pad; it never counts toward, or bypasses, the 5-fail PIN lockout.
 */
object Bio {
    private const val ALIAS = "cl_screenlock_bio_v1"
    fun capability(context: Context): BiometricOfferPlan.Capability = runCatching {
        when {
            Build.VERSION.SDK_INT >= 30 -> when (context.getSystemService(BiometricManager::class.java).canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG)) {
                BiometricManager.BIOMETRIC_SUCCESS -> BiometricOfferPlan.Capability.Ready
                BiometricManager.BIOMETRIC_ERROR_NONE_ENROLLED -> BiometricOfferPlan.Capability.NotEnrolled
                else -> BiometricOfferPlan.Capability.Unavailable
            }
            Build.VERSION.SDK_INT >= 28 -> @Suppress("DEPRECATION") context.getSystemService(android.hardware.fingerprint.FingerprintManager::class.java).let { fm ->
                when { fm == null || !fm.isHardwareDetected -> BiometricOfferPlan.Capability.Unavailable; fm.hasEnrolledFingerprints() -> BiometricOfferPlan.Capability.Ready; else -> BiometricOfferPlan.Capability.NotEnrolled }
            }
            else -> BiometricOfferPlan.Capability.Unavailable
        }
    }.getOrDefault(BiometricOfferPlan.Capability.Unavailable)
    fun available(context: Context): Boolean = capability(context) == BiometricOfferPlan.Capability.Ready

    private val ks get() = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    fun deleteKey() { runCatching { ks.deleteEntry(ALIAS) } }
    private fun makeKey() {
        deleteKey()
        val g = javax.crypto.KeyGenerator.getInstance(android.security.keystore.KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        g.init(android.security.keystore.KeyGenParameterSpec.Builder(ALIAS, android.security.keystore.KeyProperties.PURPOSE_ENCRYPT or android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_CBC).setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_PKCS7)
            .setUserAuthenticationRequired(true).setInvalidatedByBiometricEnrollment(true).build())
        g.generateKey()
    }
    /** An encrypt cipher on the key; null when the key is gone or was invalidated by a biometric change. */
    private fun cipher(): javax.crypto.Cipher? = runCatching {
        val key = ks.getKey(ALIAS, null) as? javax.crypto.SecretKey ?: return null
        javax.crypto.Cipher.getInstance("AES/CBC/PKCS7Padding").also { it.init(javax.crypto.Cipher.ENCRYPT_MODE, key) }
    }.getOrNull()

    @Volatile var inFlight = false
        private set

    /** enrol = turning the toggle on (creates the key). onInvalid = the biometrics changed: turn the toggle off. */
    fun prompt(activity: Activity, enrol: Boolean, onOk: () -> Unit, onInvalid: () -> Unit = {}, onFail: (String) -> Unit = {}) {
        if (Build.VERSION.SDK_INT < 28) { onFail("Not supported on this Android version."); return }
        // The unlock prompt can be asked for twice (Activity.onResume and the lock screen's own effect): one prompt at a time.
        if (!enrol && inFlight) return
        if (enrol) runCatching { makeKey() }.onFailure { onFail("Couldn’t set up biometrics."); return }
        val c = cipher()
        if (c == null) { deleteKey(); if (!enrol) onInvalid() else onFail("Couldn’t set up biometrics."); return }
        val exec = Executors.newSingleThreadExecutor()
        val handler = android.os.Handler(android.os.Looper.getMainLooper())
        if (!enrol) inFlight = true
        LockTrace.mark("prompt-requested")
        val b = BiometricPrompt.Builder(activity).setTitle(if (enrol) "Turn on fingerprint unlock" else "Unlock Cipherline").setSubtitle("Your PIN always works too")
            .setNegativeButton("Use PIN", exec) { _, _ -> inFlight = false; handler.post { onFail("") } }
        if (Build.VERSION.SDK_INT >= 30) b.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG)
        b.build().authenticate(BiometricPrompt.CryptoObject(c), CancellationSignal(), exec, object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) {
                inFlight = false
                LockTrace.mark("prompt-succeeded")
                // The key only opens after a real biometric match; prove it by using it once.
                val ok = runCatching { result?.cryptoObject?.cipher?.doFinal(ByteArray(1)) }.isSuccess
                handler.post { if (ok) onOk() else { if (enrol) deleteKey(); onFail("Biometric check failed.") } }
            }
            override fun onAuthenticationError(code: Int, msg: CharSequence?) { inFlight = false; handler.post { onFail(msg?.toString() ?: "") } }
        })
    }
}

/** One hook at the app root: lock triggers, the app-switcher shield, and the lock screen itself. */
@Composable
fun ScreenLockHost() {
    val context = LocalContext.current
    val activity = context as? Activity
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val s = ScreenLock.current()
    DisposableEffect(lifecycle) {
        val obs = LifecycleEventObserver { _, e ->
            when (e) {
                Lifecycle.Event.ON_STOP -> ScreenLock.onStop()
                Lifecycle.Event.ON_START -> ScreenLock.onStart()
                else -> {}
            }
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }
    // The screen turning off is the phone's own "screen lock".
    DisposableEffect(s.enabled, s.lockOnOsLock) {
        val r = object : BroadcastReceiver() { override fun onReceive(c: Context?, i: Intent?) { if (s.lockOnOsLock) ScreenLock.lockNow() } }
        if (s.enabled) context.registerReceiver(r, IntentFilter(Intent.ACTION_SCREEN_OFF))
        onDispose { if (s.enabled) runCatching { context.unregisterReceiver(r) } }
    }
    // Inactivity while the app stays open.
    // Only while the app is on screen (WhileStarted): a stopped activity is not "inactivity", and the 5 s timer kept the CPU waking in the
    // background. The check runs the moment the app returns, so a timeout that elapsed while away still locks before anything is usable.
    WhileStarted(s.enabled to s.timeoutMinutes) {
        if (!s.enabled || s.timeoutMinutes <= 0) return@WhileStarted
        while (true) {
            if (!ScreenLock.isLocked() && ScreenLock.inactiveFor() >= s.timeoutMinutes * 60_000L) ScreenLock.lockNow()
            delay(5_000)
        }
    }
    // The app-switcher thumbnail never shows the chat while a lock is set.
    DisposableEffect(s.enabled) {
        if (activity != null && s.enabled) {
            if (Build.VERSION.SDK_INT >= 33) activity.setRecentsScreenshotEnabled(false)
        }
        val obs = LifecycleEventObserver { _, e ->
            val w = activity?.window ?: return@LifecycleEventObserver
            if (Build.VERSION.SDK_INT < 33 && s.enabled) {
                // Before 13 the only way to blank the snapshot is the secure flag, held while we are paused.
                if (e == Lifecycle.Event.ON_PAUSE) w.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                if (e == Lifecycle.Event.ON_RESUME && runCatching { Core.engine.setting(SCREEN_CAPTURE_KEY) != "true" }.getOrDefault(true)) w.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
            }
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs); if (Build.VERSION.SDK_INT >= 33 && runCatching { Core.engine.setting(SCREEN_CAPTURE_KEY) != "true" }.getOrDefault(true)) activity?.setRecentsScreenshotEnabled(true) }
    }
    // First-frame cover: the Dialog below is a separate window that attaches a beat after this composition, so the app underneath is
    // painted over right here too: no frame of content before unlock, and the prompt can be asked for before the Dialog exists.
    if (ScreenLock.isLocked()) Box(Modifier.fillMaxSize().background(Cl.Colors.abyss).pointerInput(Unit) { detectTapGestures { } })
    // A full-screen Dialog is its own window, so the lock sits above any open bottom sheet or dialog.
    if (ScreenLock.isLocked()) androidx.compose.ui.window.Dialog(
        onDismissRequest = { activity?.moveTaskToBack(true) },
        properties = androidx.compose.ui.window.DialogProperties(dismissOnBackPress = true, dismissOnClickOutside = false, usePlatformDefaultWidth = false, decorFitsSystemWindows = false),
    ) {
        (LocalView.current.parent as? androidx.compose.ui.window.DialogWindowProvider)?.window?.let { w ->
            w.setLayout(WindowManager.LayoutParams.MATCH_PARENT, WindowManager.LayoutParams.MATCH_PARENT)
        }
        LockScreen(activity)
    }
}

@Composable
private fun LockScreen(activity: Activity?) {
    val s = ScreenLock.current()
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    var pin by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var forgot by remember { mutableStateOf(false) }
    var now by remember { mutableStateOf(SystemClock.elapsedRealtime()) }
    val cooldown = ((ScreenLock.lockedOutUntil - now) / 1000 + 1).toInt().coerceAtLeast(0).takeIf { ScreenLock.lockedOutUntil > now } ?: 0
    LaunchedEffect(ScreenLock.lockedOutUntil) { while (SystemClock.elapsedRealtime() < ScreenLock.lockedOutUntil) { now = SystemClock.elapsedRealtime(); delay(500) }; now = SystemClock.elapsedRealtime() }
    val bio = s.biometric && !ScreenLock.unreadable && ScreenLock.biometricAvailable(context)
    fun tryBio() { if (activity != null) ScreenLock.requestBiometric(activity) }
    val owner = LocalLifecycleOwner.current
    // The system refuses a prompt from an app that is not yet foreground ("Caller is not foreground"): wait for RESUMED, then ask at once
    // (the old extra 1.2 s "settle" delay is gone; Activity.onResume usually asked already, and a prompt in flight is not doubled).
    LaunchedEffect(bio) {
        LockTrace.mark("lock-screen-composed")
        if (bio && activity != null) {
            while (!owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) delay(50)
            ScreenLock.autoBiometric(activity, resumed = true)   // once per lock event (LockLifecycle), never a re-ask after a cancel
        }
    }
    // A message from a prompt that ran before this screen existed.
    LaunchedEffect(ScreenLock.notice) { ScreenLock.notice?.let { error = it; ScreenLock.notice = null } }

    fun submit(p: String) {
        scope.launch {
            busy = true
            val r = ScreenLock.unlock(p)
            busy = false
            if (ScreenLock.isLocked()) { error = r ?: "Wrong PIN. Try again."; pin = ""; delay(500); }
        }
    }
    fun press(d: String) {
        if (busy || cooldown > 0 || pin.length >= s.pinLength) return
        error = null
        pin += d
        if (pin.length == s.pinLength) submit(pin)
    }

    Box(Modifier.fillMaxSize().background(Cl.Colors.abyss).pointerInput(Unit) { detectTapGestures { } }.statusBarsPadding().navigationBarsPadding().semantics { contentDescription = "Cipherline is locked" }) {
        Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 16.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            Box(Modifier.size(56.dp).background(Cl.Colors.lume.copy(alpha = 0.1f), CircleShape).border(1.dp, Cl.Colors.lume.copy(alpha = 0.25f), CircleShape), contentAlignment = Alignment.Center) { ClIcon(ClIcons.Lock, 26.dp, Cl.Colors.lume) }
            ClText("Cipherline is locked", Cl.Roles.display, modifier = Modifier.padding(top = 16.dp), align = TextAlign.Center)
            ClText(if (ScreenLock.unreadable) "Couldn’t read your lock settings, so Cipherline stays locked." else "Enter your PIN to unlock.", Cl.Roles.body, ClTone.Tertiary, modifier = Modifier.padding(top = 4.dp, bottom = 20.dp), align = TextAlign.Center)
            if (ScreenLock.unreadable) ClButton("Try again", { ScreenLock.retryLoad() }, size = ClButtonSize.Sm)
            Row(horizontalArrangement = Arrangement.spacedBy(14.dp), modifier = Modifier.semantics { contentDescription = "${pin.length} of ${s.pinLength} digits entered" }) {
                repeat(s.pinLength) { i ->
                    val on = i < pin.length
                    Box(Modifier.size(14.dp).clip(CircleShape).background(if (on) (if (error != null) Cl.Colors.flash else Cl.Colors.lume) else Cl.Colors.raise).border(1.dp, if (error != null) Cl.Colors.flash else Cl.Colors.border, CircleShape))
                }
            }
            ClText(
                if (cooldown > 0) "Too many attempts. Try again in ${cooldown}s." else error ?: " ", Cl.Roles.bodySm,
                if (cooldown > 0 || error != null) ClTone.Careful else ClTone.Tertiary, modifier = Modifier.padding(top = 12.dp, bottom = 8.dp), align = TextAlign.Center,
            )
            Keypad(enabled = !busy && cooldown == 0 && !ScreenLock.unreadable && !ScreenLock.signingOut, onDigit = ::press, onBackspace = { if (pin.isNotEmpty()) { pin = pin.dropLast(1); error = null } }, bio = bio, onBio = { tryBio() })
            if (!forgot) {
                Box(Modifier.padding(top = 12.dp)) { ClButton("Forgot your PIN?", { forgot = true }, variant = ClButtonVariant.Link, size = ClButtonSize.Sm) }
            } else {
                ClText("This turns Screen Lock off and signs you out on this device. Nothing else is lost. Sign back in with your account password to pick up where you left off.", Cl.Roles.caption, ClTone.Secondary, modifier = Modifier.padding(top = 14.dp, bottom = 10.dp), align = TextAlign.Center)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Cancel", { forgot = false; }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !ScreenLock.signingOut)
                    ClButton(if (ScreenLock.signingOut) "Signing out…" else "Sign out", { scope.launch { ScreenLock.forgotSignOut() } }, variant = ClButtonVariant.Danger, size = ClButtonSize.Sm, icon = ClIcons.SignOut, enabled = !ScreenLock.signingOut)
                }
                ScreenLock.signOutError?.let { ClText(it, Cl.Roles.caption, ClTone.Careful, modifier = Modifier.padding(top = 10.dp), align = TextAlign.Center) }
            }
        }
    }
}

/** A phone number pad: 72 dp keys (well past the 48 dp minimum), thumb-reachable. */
@Composable
private fun Keypad(enabled: Boolean, onDigit: (String) -> Unit, onBackspace: () -> Unit, bio: Boolean = false, onBio: () -> Unit = {}) {
    val rows = listOf(listOf("1", "2", "3"), listOf("4", "5", "6"), listOf("7", "8", "9"))
    // usertest3: on a narrow phone the third column did not fit and its keys were squeezed into
    // pills; the keys shrink with the width (never under 56 dp) and stay round.
    androidx.compose.foundation.layout.BoxWithConstraints(contentAlignment = Alignment.Center) {
    val gap = 20.dp
    val k = ((maxWidth - gap * 2) / 3).coerceIn(56.dp, 72.dp)
    Column(verticalArrangement = Arrangement.spacedBy(12.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        rows.forEach { r -> Row(horizontalArrangement = Arrangement.spacedBy(gap)) { r.forEach { d -> Key(d, enabled, size = k) { onDigit(d) } } } }
        Row(horizontalArrangement = Arrangement.spacedBy(gap)) {
            if (bio) Key(null, true, desc = "Use fingerprint or face", icon = ClIcons.Biometric, size = k) { onBio() } else Box(Modifier.size(k))
            Key("0", enabled, size = k) { onDigit("0") }
            Key(null, true, desc = "Delete", icon = ClIcons.ChevronLeft, size = k) { onBackspace() }
        }
    }
    }
}

@Composable
private fun Key(label: String?, enabled: Boolean, desc: String? = null, icon: chat.cipherline.nativeapp.design.ClIconData? = null, size: androidx.compose.ui.unit.Dp = 72.dp, onClick: () -> Unit) {
    Box(
        Modifier.size(size).clip(CircleShape).background(if (label != null) Cl.Colors.deep else Cl.Colors.abyss).border(1.dp, if (label != null) Cl.Colors.border else Cl.Colors.abyss, CircleShape)
            .clickable(enabled = enabled, onClick = onClick).semantics { contentDescription = desc ?: label ?: "" },
        contentAlignment = Alignment.Center,
    ) {
        if (label != null) ClText(label, Cl.Roles.display, if (enabled) ClTone.Body else ClTone.Tertiary)
        else if (icon != null) ClIcon(icon, 24.dp, Cl.Colors.muted)
    }
}

// ── Settings card ────────────────────────────────────────────────────────────────────────────

private sealed interface LockFlow {
    data class Setup(val step: String = "choose", val length: Int = 6, val first: String = "") : LockFlow
    data class Change(val step: String = "current", val current: String = "", val length: Int = 6) : LockFlow
    data object Disable : LockFlow
}

private val TIMEOUTS = listOf(
    SdOption("-1", "As soon as I leave"), SdOption("0", "Never (manual only)"), SdOption("1", "1 minute"), SdOption("5", "5 minutes"),
    SdOption("15", "15 minutes"), SdOption("30", "30 minutes"), SdOption("60", "1 hour"),
)

/** Privacy & Safety → Screen Lock (desktop `ScreenLockSettings`). */
@Composable
fun ScreenLockCard() {
    val s = ScreenLock.current()
    val context = LocalContext.current
    var flow by remember { mutableStateOf<LockFlow?>(null) }
    // One-shot "hide previews?" card, raised only by a successful first-time setup.
    var suggest by remember { mutableStateOf<String?>(null) }
    var bioOffer by remember { mutableStateOf(false) }
    var bioNote by remember { mutableStateOf<String?>(null) }
    SdCard("Screen Lock", info = "A lock screen, not extra encryption: your messages are protected the same way either way.") {
        SdRow(
            "Require a PIN to use Cipherline",
            value = if (s.enabled) "On · ${s.pinLength}-digit PIN" else "Off",
            icon = if (s.enabled) ClIcons.Lock else ClIcons.Lock, first = true,
            control = {
                if (s.enabled) ClButton("Turn off", { flow = LockFlow.Disable }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                else ClButton("Set up", { flow = LockFlow.Setup() }, size = ClButtonSize.Sm)
            },
        )
        if (s.enabled && bioOffer && BiometricOfferPlan.shouldOffer(true, Bio.capability(context), s.biometric)) {
            Column(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText("Unlock with your fingerprint or face instead of typing the PIN? The PIN always stays available.", Cl.Roles.bodySm, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Turn on", { (context as? Activity)?.let { act -> ScreenLock.enableBiometric(act, { bioOffer = false }, { m -> if (m.isNotBlank()) bioNote = m }) } }, size = ClButtonSize.Sm)
                    ClButton("Not now", { bioOffer = false }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
        }
        if (s.enabled && suggest == "offer") {
            Column(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                ClText("Notifications can still show message text while Cipherline is locked. Hide message previews?", Cl.Roles.bodySm, ClTone.Secondary)
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ClButton("Hide previews", { suggest = if (runCatching { Core.engine.setSetting("notif.show_preview", "hidden") }.isSuccess) "done" else "failed" }, size = ClButtonSize.Sm)
                    ClButton("Keep as is", { suggest = null }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm)
                }
            }
        }
        if (suggest == "failed") ClText("Couldn’t save that. Message previews are unchanged.", Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(vertical = 8.dp))
        if (ScreenLock.saveFailed) ClText("Couldn’t save your lock settings. Nothing was changed.", Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(vertical = 8.dp))
        if (s.enabled && suggest == "done") ClText("Message previews hidden. Notifications will say “New message”. Change this any time in Notifications settings.", Cl.Roles.bodySm, ClTone.Ok, modifier = Modifier.padding(vertical = 8.dp))
        if (s.enabled) {
            SdRow("Change PIN", icon = ClIcons.Key, control = { ClButton("Change", { flow = LockFlow.Change(length = s.pinLength) }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
            if (ScreenLock.biometricAvailable(context)) SdRow("Unlock with fingerprint or face", icon = ClIcons.Shield, control = { ClToggle(s.biometric, { on ->
                if (!on) { Bio.deleteKey(); ScreenLock.update { it.copy(biometric = false) }; bioNote = null }
                else (context as? Activity)?.let { act -> ScreenLock.enableBiometric(act, { bioNote = null; bioOffer = false }, { m -> if (m.isNotBlank()) bioNote = m }) }
            }) })
            // UT-N: "where's fingerprint?" — the row was simply absent without enrolled biometrics.
            else SdRow("Unlock with fingerprint or face", note = "Set one up in your phone’s settings first.", icon = ClIcons.Shield, enabled = false)
            bioNote?.let { ClText(it, Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(vertical = 4.dp)) }
            SdRow("Lock after", icon = ClIcons.Clock, stacked = true, control = {
                ClSelect(s.timeoutMinutes.toString(), { v -> ScreenLock.update { it.copy(timeoutMinutes = v.toInt()) } }, TIMEOUTS, "Lock after", Modifier.fillMaxWidth())
            })
            SdRow("Lock when the screen turns off", icon = ClIcons.Phone, control = { ClToggle(s.lockOnOsLock, { on -> ScreenLock.update { it.copy(lockOnOsLock = on) } }) })
            SdRow("Lock now", icon = ClIcons.Lock, control = { ClButton("Lock", { ScreenLock.lockNow() }, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm) })
        }
    }
    flow?.let { f ->
        PinFlowSheet(f, onClose = { flow = null }, onSetup = {
            bioOffer = true
            suggest = if (runCatching { Core.engine.setting("notif.show_preview") }.getOrNull().let { it == null || it == "full" } && runCatching { Core.engine.setting("notif.lock_screen") }.getOrNull() == "show") "offer" else null   // B4: with no explicit lock-screen choice, content is already hidden while Screen Lock is on
        })
    }
}

/** The PIN set-up sheet on its own (the first-run setup's privacy step). */
@Composable
fun PinSetupSheet(onClose: () -> Unit, onSet: () -> Unit) = PinFlowSheet(LockFlow.Setup(), onClose, onSet)

/** "Enter your PIN to turn off Screen Lock" on its own (the first-run setup's privacy step). */
@Composable
fun PinDisableSheet(onClose: () -> Unit) = PinFlowSheet(LockFlow.Disable, onClose, {})

/**
 * First-run follow-up to a PIN just set: "Unlock with fingerprint or face too?". Same enable path as the Settings toggle
 * ([ScreenLock.enableBiometric]: one real OS biometric prompt, then the setting is stored). Declining or cancelling leaves the PIN alone.
 */
@Composable
fun BiometricOfferSheet(onClose: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onClose)
    @Suppress("NAME_SHADOWING") val onClose: () -> Unit = { sheet.close() }
    val activity = LocalContext.current as? Activity
    var error by remember { mutableStateOf<String?>(null) }
    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 22.dp).padding(bottom = 16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            ClText("Privacy", Cl.Roles.sectionLabel, ClTone.Accent, uppercase = true)
            ClText(BiometricOfferPlan.TITLE, Cl.Roles.spaceTitle)
            ClText(BiometricOfferPlan.BODY, Cl.Roles.body, ClTone.Secondary)
            error?.let { ClText(it, Cl.Roles.fieldNote, ClTone.Careful) }
            ClButton(BiometricOfferPlan.ACCEPT, { activity?.let { a -> error = null; ScreenLock.enableBiometric(a, onClose) { m -> if (m.isNotBlank()) error = m } } ?: onClose() }, fullWidth = true, modifier = Modifier.padding(top = 6.dp))
            ClButton(BiometricOfferPlan.DECLINE, onClose, variant = ClButtonVariant.Ghost, fullWidth = true)
        }
    }
}

@OptIn(androidx.compose.material3.ExperimentalMaterial3Api::class)
@Composable
private fun PinFlowSheet(start: LockFlow, onClose: () -> Unit, onSetup: () -> Unit) {
    val sheet = chat.cipherline.nativeapp.design.rememberClSheet(onClose)
    // usability2 #4: every close slides the sheet away (a raw ModalBottomSheet vanished in one frame).
    @Suppress("NAME_SHADOWING") val onClose: () -> Unit = { sheet.close() }
    var flow by remember { mutableStateOf(start) }
    var pin by remember { mutableStateOf("") }
    var error by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val cur = ScreenLock.current()
    val f = flow
    val chooseStep = (f is LockFlow.Setup && f.step == "choose") || (f is LockFlow.Change && f.step == "choose")
    val length = when (f) { is LockFlow.Setup -> f.length; is LockFlow.Change -> f.length; LockFlow.Disable -> cur.pinLength }
    val title = when {
        f is LockFlow.Setup && f.step == "choose" -> "Choose your PIN length"
        f is LockFlow.Setup && f.step == "enter" -> "Choose a ${f.length}-digit PIN"
        f is LockFlow.Setup -> "Confirm your PIN"
        f is LockFlow.Change && f.step == "current" -> "Enter your current PIN"
        f is LockFlow.Change && f.step == "choose" -> "Choose your PIN length"
        f is LockFlow.Change -> "Choose a new ${f.length}-digit PIN"
        else -> "Enter your PIN to turn off Screen Lock"
    }

    fun chooseLength(len: Int) { flow = when (val x = flow) { is LockFlow.Setup -> x.copy(step = "enter", length = len); is LockFlow.Change -> x.copy(step = "new", length = len); else -> x }; pin = ""; error = null }

    fun submit(code: String) {
        scope.launch {
            val x = flow
            when {
                x is LockFlow.Setup && x.step == "enter" -> { flow = x.copy(step = "confirm", first = code); pin = ""; error = null }
                x is LockFlow.Setup -> {
                    if (code != x.first) { error = "PINs didn’t match. Let’s try again."; flow = x.copy(step = "enter", first = ""); pin = ""; return@launch }
                    busy = true; val saved = runCatching { ScreenLock.setPin(code, x.length) }.isSuccess; busy = false
                    if (!saved) { error = "Couldn’t save your PIN. Screen Lock was not changed."; pin = ""; return@launch }
                    onSetup(); onClose()
                }
                x is LockFlow.Change && x.step == "current" -> { flow = x.copy(step = "choose", current = code); pin = ""; error = null }
                x is LockFlow.Change -> {
                    busy = true; val ok = ScreenLock.changePin(x.current, code, x.length); busy = false
                    if (!ok) { error = if (ScreenLock.saveFailed) "Couldn’t save your new PIN. It was not changed." else "Current PIN was incorrect."; flow = LockFlow.Change(length = cur.pinLength); pin = "" } else onClose()
                }
                else -> {
                    busy = true; val ok = ScreenLock.disable(code); busy = false
                    if (!ok) { error = if (ScreenLock.saveFailed) "Couldn’t save that. Screen Lock is still on." else "Wrong PIN."; pin = "" } else onClose()
                }
            }
        }
    }
    fun press(d: String) { if (busy || chooseStep || pin.length >= length) return; error = null; pin += d; if (pin.length == length) submit(pin) }

    chat.cipherline.nativeapp.design.ClSheet(sheet) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 20.dp).padding(bottom = 16.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            ClText(title, Cl.Roles.title, align = TextAlign.Center)
            ClText(
                if (chooseStep) "Four digits is quicker, six is harder to guess." else if (f === LockFlow.Disable) "Enter your PIN to stop requiring it." else "Stays on this device.",
                Cl.Roles.caption, ClTone.Tertiary, modifier = Modifier.padding(top = 4.dp, bottom = 14.dp), align = TextAlign.Center,
            )
            if (chooseStep) {
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp), modifier = Modifier.padding(bottom = 12.dp)) {
                    ClButton("4 digits", { chooseLength(4) }, variant = ClButtonVariant.Ghost)
                    ClButton("6 digits", { chooseLength(6) })
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    repeat(length) { i -> Box(Modifier.size(14.dp).clip(CircleShape).background(if (i < pin.length) Cl.Colors.lume else Cl.Colors.raise).border(1.dp, Cl.Colors.border, CircleShape)) }
                }
                ClText(error ?: " ", Cl.Roles.bodySm, ClTone.Careful, modifier = Modifier.padding(top = 10.dp, bottom = 8.dp), align = TextAlign.Center)
                Keypad(enabled = !busy, onDigit = ::press, onBackspace = { if (pin.isNotEmpty()) { pin = pin.dropLast(1); error = null } })
            }
            Box(Modifier.padding(top = 12.dp)) { ClButton("Cancel", onClose, variant = ClButtonVariant.Ghost, size = ClButtonSize.Sm, enabled = !busy) }
        }
    }
}
