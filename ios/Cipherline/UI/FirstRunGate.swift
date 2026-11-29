import SwiftUI
import UIKit

/// ios-verify-fixes #6: the live state behind `FirstRunPlan` (the pure order). AppRoot feeds it (onboarding done, the storage
/// question, the history / backup offers); `Push.syncToken` asks the system notification question only on its step and never
/// over an app sheet; the device-review card (DeviceTrust) waits for everything before it.
@MainActor
final class FirstRunGate: ObservableObject {
    static let shared = FirstRunGate()
    @Published private(set) var state = FirstRunPlan.State()
    var step: FirstRunPlan.Step { FirstRunPlan.step(state) }
    var mayShowDeviceReview: Bool { FirstRunPlan.mayShowDeviceReview(state) }

    func update(onboardingDone: Bool, storagePending: Bool, historyOffer: Bool, backupOffer: Bool) {
        var s = state
        s.onboardingDone = onboardingDone; s.storagePending = storagePending; s.historyOffer = historyOffer; s.backupOffer = backupOffer
        if s != state { state = s }
    }
    func notifications(unasked: Bool) { if state.notificationsUnasked != unasked { state.notificationsUnasked = unasked } }
    func signedOut() { state = FirstRunPlan.State() }

    /// Something the app presented (a sheet, a full-screen cover such as the storage card) is on screen.
    static var sheetUp: Bool {
        let root = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first?.rootViewController
        return root?.presentedViewController != nil
    }
    func mayAskNotifications() -> Bool { FirstRunPlan.mayAskNotifications(state, sheetUp: Self.sheetUp) }

    /// The prompt was held only because a sheet was up: look again shortly (bounded; any step change also re-asks).
    private var retries = 0
    func retryLater(_ again: @escaping @MainActor () -> Void) {
        guard retries < 90 else { return }
        retries += 1
        Task { @MainActor in try? await Task.sleep(nanoseconds: 2_000_000_000); again() }
    }
}
