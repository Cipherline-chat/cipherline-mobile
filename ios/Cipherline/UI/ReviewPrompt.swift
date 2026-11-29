import StoreKit
import UIKit

/// "Rate the app" on iOS: Apple's system review request ONLY (App Store guideline 5.6.1 forbids a custom prompt; the system shows it at most
/// 3 times a year by itself). No "are you happy?" screening, no incentive, no network call, no telemetry: the counters live in the core's
/// encrypted store. WHEN to ask is `cl_sync::review_prompt` (see `ReviewPromptPlan.swift`).
@MainActor
enum ReviewPrompt {
    /// A crash-recovery / error dialog was shown in this process: no ask in the same session.
    private(set) static var errorThisSession = false
    static func noteError() { errorThisSession = true }

    /// Where the app is right now. Unresolved onboarding counts as onboarding (the safe side).
    static func gates() -> ReviewGatesFfi {
        let ob = OnboardingGate.shared
        let inCall: Bool = { if case .idle = CallManager.shared.state { return false }; return true }()
        return ReviewGatesFfi(onboarding: ob.active || !ob.resolved, locked: ScreenLock.shared.locked || ScreenLock.shared.unreadable, inCall: inCall, errorThisSession: errorThisSession)
    }

    /// The app is on screen: today counts as an open day.
    static func noteOpen() {
        let e = Core.shared.engine
        DispatchQueue.global(qos: .utility).async { if e.isSignedIn() { e.reviewNoteOpen(tzOffsetSecs: ReviewPromptPlan.tzOffsetSeconds()) } }
    }

    /// A message was just sent from a conversation (the core already counted it).
    static func afterMessage() {
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64(ReviewPromptPlan.settleSecondsAfterMessage * 1e9))
            if Core.shared.engine.reviewCheckAfterMessage(isIos: true, gates: gates()) { request() }
        }
    }

    /// A call just ended the normal way (hung up / ended). `secs` = how long it lasted; the core decides whether that is long enough.
    static func afterCall(secs: UInt32) {
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64(ReviewPromptPlan.settleSecondsAfterCall * 1e9)) // gates are read AFTER this: a call started right away blocks the ask
            if Core.shared.engine.reviewCheckAfterCall(isIos: true, durationSecs: secs, endedNormally: true, gates: gates()) { request() }
        }
    }

    /// Apple's own prompt; the system decides whether to show it.
    private static func request() {
        guard let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first(where: { $0.activationState == .foregroundActive }) else { return }
        SKStoreReviewController.requestReview(in: scene)
    }
}
