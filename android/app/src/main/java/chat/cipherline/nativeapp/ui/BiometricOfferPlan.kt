package chat.cipherline.nativeapp.ui

/**
 * "Unlock with fingerprint or face too?" — the follow-up offered right after a PIN is set. Pure (unit-tested in
 * `BiometricOfferPlanTest`); the twin of iOS `BiometricOfferPlan`. The prompt only ever shows when it can actually
 * be honoured: biometrics usable AND enrolled, and not already on. Anything else skips it silently.
 */
object BiometricOfferPlan {
    /** What the phone can do right now (from [Bio.capability]). */
    enum class Capability { Ready, NotEnrolled, Unavailable }

    /** @param pinJustSet the PIN was set in this very flow (first-run setup, or Settings → Screen Lock → Set up). */
    fun shouldOffer(pinJustSet: Boolean, capability: Capability, alreadyEnabled: Boolean): Boolean =
        pinJustSet && capability == Capability.Ready && !alreadyEnabled

    const val TITLE = "Unlock with fingerprint or face too?"
    const val BODY = "Skip typing your PIN each time. Your PIN still works as a backup, and you can change this any time in Settings → Privacy & Safety."
    const val ACCEPT = "Use fingerprint or face"
    const val DECLINE = "Not now"
}
