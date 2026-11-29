import Foundation

/// "Unlock with Face ID too?" — the follow-up offered right after a PIN is set (first-run Privacy step, and Settings → Screen Lock → Set up).
/// Pure (logic-tested in `BiometricOfferPlanTests`); the twin of Android's `BiometricOfferPlan`. The prompt only shows when it can be honoured:
/// biometrics usable AND enrolled, and not already on. Anything else skips it silently.
enum BiometricOfferPlan {
    enum Kind: Equatable { case faceID, touchID, opticID, generic }
    enum Capability: Equatable { case ready(Kind), notEnrolled, unavailable }

    /// `pinJustSet`: the PIN was set in this very flow.
    static func shouldOffer(pinJustSet: Bool, capability: Capability, alreadyEnabled: Bool) -> Bool {
        guard pinJustSet, !alreadyEnabled, case .ready = capability else { return false }
        return true
    }

    static func name(_ k: Kind) -> String {
        switch k { case .faceID: "Face ID"; case .touchID: "Touch ID"; case .opticID: "Optic ID"; case .generic: "biometrics" }
    }
    static func title(_ k: Kind) -> String { k == .generic ? "Unlock with biometrics too?" : "Unlock with \(name(k)) too?" }
    static func body(_ k: Kind) -> String {
        "Skip typing your PIN each time. Your PIN still works as a backup, and you can change this any time in Settings → Privacy & Safety."
    }
    static func accept(_ k: Kind) -> String { k == .generic ? "Use biometrics" : "Use \(name(k))" }
    static let decline = "Not now"
}
