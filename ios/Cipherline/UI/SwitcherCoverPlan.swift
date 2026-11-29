import Foundation

/// B5 (owner decision 2026-11-27, IOS-02): when the app-switcher cover is up. Pure, so the logic tests pin it.
///
/// The cover used to exist only with "Hide from screenshots & recordings" (default off), so with Screen Lock ON the app-switcher snapshot still showed the chat.
/// Now Screen Lock alone is enough: whenever it is on, the window-level cover (above sheets, full-screen covers and the lock window) goes up the moment the app
/// resigns active, i.e. BEFORE iOS takes its snapshot. Screen recording / mirroring is still only the shield's business.
enum SwitcherCoverPlan {
    /// The top-level `SnapshotCover` window (covers everything, sheets included).
    static func windowNeeded(shield: Bool, screenLockOn: Bool) -> Bool { shield || screenLockOn }

    /// The in-tree `CaptureShield` overlay.
    static func overlayNeeded(shield: Bool, screenLockOn: Bool, captured: Bool, active: Bool) -> Bool {
        (shield && (captured || !active)) || (screenLockOn && !active)
    }
}
