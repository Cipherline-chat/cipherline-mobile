package chat.cipherline.nativeapp.near

import android.app.Activity
import android.content.Context
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.os.Build
import android.os.CancellationSignal
import android.os.Handler
import android.os.Looper
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import chat.cipherline.nativeapp.ui.ScreenLock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import uniffi.cl_ffi.BioOutcomeFfi
import java.util.concurrent.Executors
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey

/**
 * The gate in front of every approval. There is no path that approves without it: the core signs nothing until it has our `Passed` for the request it
 * asked about, and every branch here ends in [Near.gateResult] (Passed only after a real authentication).
 *
 *  1. BiometricPrompt, class 3 + device credential (API 30+), bound to a Keystore AES key that needs a FRESH authentication for every use
 *     (`setUserAuthenticationParameters(0, ...)`); the key is used once so the proof is the Keystore's, not a callback flag. API 28-29: biometric only.
 *  2. No secure lock screen / nothing enrolled: the Cipherline app PIN (Screen Lock), when it is on.
 *  3. Neither: Failed. The sheet says why instead of approving.
 */
object ApproveGate {
    enum class Mode { Biometric, AppPin, None }
    private const val ALIAS = "cl_near_approve_v1"
    private val handler = Handler(Looper.getMainLooper())
    /** Set while the in-app PIN dialog is up (the UI collects it). */
    val pinRequest = MutableStateFlow<String?>(null)

    fun mode(context: Context): Mode {
        val canAuth: Int = if (Build.VERSION.SDK_INT >= 30) {
            val bm = context.getSystemService(BiometricManager::class.java)
            runCatching { bm.canAuthenticate(BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL) }.getOrDefault(-1)
        } else if (Build.VERSION.SDK_INT >= 28 && chat.cipherline.nativeapp.ui.Bio.available(context)) 0 else 11
        val pinOn = ScreenLock.current().enabled && ScreenLock.current().verifier != null
        return when (decideGate(canAuth, pinOn)) { GateKind.Biometric -> Mode.Biometric; GateKind.AppPin -> Mode.AppPin; GateKind.None -> Mode.None }
    }

    private fun key(): SecretKey {
        val ks = java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val g = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val b = KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_CBC).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_PKCS7).setUserAuthenticationRequired(true)
        if (Build.VERSION.SDK_INT >= 30) b.setUserAuthenticationParameters(0, KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL)
        g.init(b.build())
        return g.generateKey()
    }
    private fun cipher(): Cipher? = runCatching { Cipher.getInstance("AES/CBC/PKCS7Padding").also { it.init(Cipher.ENCRYPT_MODE, key()) } }.getOrElse {
        runCatching { java.security.KeyStore.getInstance("AndroidKeyStore").apply { load(null) }.deleteEntry(ALIAS) }   // invalidated: next time a fresh key
        null
    }

    fun request(id: String) {
        handler.post {
            val activity = Near.activity()
            if (activity == null) { Near.gateResult(id, BioOutcomeFfi.CANCELLED); return@post }
            when (mode(activity)) {
                Mode.Biometric -> biometric(activity, id)
                Mode.AppPin -> pinRequest.value = id
                Mode.None -> Near.gateResult(id, BioOutcomeFfi.FAILED)
            }
        }
    }

    private fun biometric(activity: Activity, id: String) {
        val c = cipher()
        if (c == null) { Near.gateResult(id, BioOutcomeFfi.FAILED); return }
        val device = Near.state.value.peerLabel ?: "this device"
        val exec = Executors.newSingleThreadExecutor()
        val b = BiometricPrompt.Builder(activity).setTitle(S.f(S.bioTitle, "device" to device)).setSubtitle(S.bioSub)
        if (Build.VERSION.SDK_INT >= 30) b.setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_STRONG or BiometricManager.Authenticators.DEVICE_CREDENTIAL)
        else b.setNegativeButton(S.bioNeg, exec) { _, _ -> handler.post { if (mode(activity) == Mode.AppPin) pinRequest.value = id else Near.gateResult(id, BioOutcomeFfi.CANCELLED) } }
        b.build().authenticate(BiometricPrompt.CryptoObject(c), CancellationSignal(), exec, object : BiometricPrompt.AuthenticationCallback() {
            override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult?) {
                // The key only opens after a real authentication; prove it by using it once.
                val ok = runCatching { result?.cryptoObject?.cipher?.doFinal(ByteArray(1)) }.isSuccess
                handler.post { Near.gateResult(id, if (ok) BioOutcomeFfi.PASSED else BioOutcomeFfi.FAILED) }
            }
            override fun onAuthenticationError(code: Int, msg: CharSequence?) {
                // User cancel / back / negative button => Cancelled (retry offered); anything else (lockout, no hardware) => Failed.
                val cancelled = code == BiometricPrompt.BIOMETRIC_ERROR_USER_CANCELED || code == BiometricPrompt.BIOMETRIC_ERROR_CANCELED
                handler.post { if (pinRequest.value != id) Near.gateResult(id, if (cancelled) BioOutcomeFfi.CANCELLED else BioOutcomeFfi.FAILED) }
            }
        })
    }

    /**
     * The in-app PIN dialog's answer. It runs in this object's OWN scope, never in the sheet's: the sheet leaves the screen the moment [pinRequest]
     * is cleared, and a coroutine launched from its `rememberCoroutineScope` is cancelled with it, which used to turn every PIN, right or wrong,
     * into `Failed` (`runCatching` swallowed the cancellation inside the check). The request stays up (the sheet shows its busy state) until
     * the check has finished.
     */
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val attempts = PinAttempts()
    fun answerPin(id: String, pin: String?) { scope.launch { pinAnswered(id, pin) } }

    suspend fun pinAnswered(id: String, pin: String?) {
        val now = android.os.SystemClock.elapsedRealtime()
        // 5 wrong PINs lock this gate for a minute (the Screen Lock's own throttle does not cover this path).
        val ok = pin != null && !attempts.blocked(now) && runCatching { ScreenLock.check(pin) }.getOrDefault(false)
        if (pin != null && !attempts.blocked(now)) attempts.record(ok, now)
        pinRequest.value = null
        Near.gateResult(id, if (pin == null) BioOutcomeFfi.CANCELLED else if (ok) BioOutcomeFfi.PASSED else BioOutcomeFfi.FAILED)
    }
}
