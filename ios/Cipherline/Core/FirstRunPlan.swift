import Foundation

/// ios-verify-fixes #6 (three verifiers on fresh simulators: the device-added card behind the "Set up storage" card, the storage
/// card with the notification permission prompt over it, then a "No message history" sheet): the first-run surfaces come ONE AT
/// A TIME, in this order — onboarding, storage on this device, the history offer, the restore-a-backup offer, the system
/// notification permission prompt, the "devices on your account" review card. Pure (logic-tested in `FirstRunPlanTests`).
enum FirstRunPlan {
    enum Step: Equatable { case onboarding, storage, history, backup, notifications, deviceReview, done }

    struct State: Equatable {
        /// The onboarding / first-run setup overlay has finished this session.
        var onboardingDone = false
        /// The storage question is up, or not checked yet.
        var storagePending = true
        /// The history offer ("No message history") is wanted.
        var historyOffer = false
        /// The restore-a-backup offer is wanted.
        var backupOffer = false
        /// The system notification prompt has not been answered yet (and notifications are on in the app's settings).
        /// nil = not known yet: treated as "still to ask", so nothing after it shows early.
        var notificationsUnasked: Bool? = nil
        /// The "these are the devices on your account" card wants to show.
        var deviceReview = false
    }

    static func step(_ s: State) -> Step {
        if !s.onboardingDone { return .onboarding }
        if s.storagePending { return .storage }
        if s.historyOffer { return .history }
        if s.backupOffer { return .backup }
        if s.notificationsUnasked ?? true { return .notifications }
        if s.deviceReview { return .deviceReview }
        return .done
    }

    /// May the system notification prompt be shown now? Only on its own step, and never while an app sheet / cover is up (the
    /// system alert would sit over it). `sheetUp` = the root view controller presents something.
    static func mayAskNotifications(_ s: State, sheetUp: Bool) -> Bool {
        step(s) == .notifications && !sheetUp
    }

    /// The informational device-review card waits for everything before it. (Security ALARMS — a key change, a device you did
    /// not add — are not first-run surfaces and are never held back.)
    static func mayShowDeviceReview(_ s: State) -> Bool {
        let st = step(s)
        return st == .deviceReview || st == .done
    }
}
