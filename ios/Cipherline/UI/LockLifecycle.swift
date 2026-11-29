import Foundation

/// The Screen Lock state machine, pure so `LockLifecycleTests` pins it (owner bug 2026-11-29: "Face ID … just keeps looping: it scans your face, then it
/// doesn't let you in, and it scans your face again"). Twin of Android `LockLifecycle`.
///
/// The loop: the "Lock after N minutes" check compared now with the LAST time the app went to the background, and never forgot that time. Showing the
/// Face ID sheet makes the scene go inactive → active; a successful scan unlocked, the `.active` that follows re-ran the check against the same old
/// background time (still ≥ N minutes ago), the app locked again, the new lock screen asked for Face ID again, and so on forever. A PIN worked because
/// typing it causes no scene change. Rules now:
/// - Only a real trip to the background starts the timer, and coming back CONSUMES it: an inactive → active bounce (the Face ID / passcode sheet, Control
///   Centre, a notification pulled down, an incoming-call banner) never locks.
/// - The lock screen asks for biometrics by itself ONCE per lock event (a new lock, or coming back from the background to a still-locked app), and only
///   while the app is active. A cancelled or failed scan leaves the PIN pad and the "Use Face ID" button; it is never asked for again on its own.
struct LockLifecycle: Equatable {
    private(set) var locked = false
    /// When the app last went to the background (seconds, wall clock like before); nil = not away, or already accounted for.
    private(set) var backgroundedAt: Double?
    /// The lock screen may start one biometric prompt on its own.
    private(set) var autoPromptArmed = false

    init(locked: Bool = false) { self.locked = locked; autoPromptArmed = locked }

    /// Locks (launch, "Lock now", the phone locking, a timeout). A new lock arms one automatic prompt; an existing lock is left as it is.
    mutating func lock() {
        guard !locked else { return }
        locked = true; autoPromptArmed = true
    }

    /// PIN or biometric accepted, lock turned off, signed out.
    mutating func unlock() { locked = false; autoPromptArmed = false }

    /// The app went to the background (`scenePhase == .background`; never `.inactive`).
    mutating func enteredBackground(at now: Double, enabled: Bool, timeoutMinutes: Int) {
        backgroundedAt = now
        guard enabled else { return }
        if timeoutMinutes == -1 { lock() }
        // Coming back to a still-locked app is a fresh chance for one automatic prompt (a prompt the system cancelled as we left included).
        if locked { autoPromptArmed = true }
    }

    /// The app became active. Locks when it was really away for at least the chosen time; an inactive → active bounce changes nothing.
    mutating func becameActive(at now: Double, enabled: Bool, timeoutMinutes: Int) {
        guard let at = backgroundedAt else { return }
        backgroundedAt = nil
        guard enabled, !locked, timeoutMinutes > 0 else { return }
        if now - at >= Double(timeoutMinutes) * 60 { lock() }
    }

    /// Whether the lock screen should start a biometric prompt on its own right now.
    func shouldAutoPrompt(biometricUsable: Bool, appActive: Bool, promptInFlight: Bool) -> Bool {
        locked && autoPromptArmed && biometricUsable && appActive && !promptInFlight
    }

    /// The automatic prompt was started: no other one for this lock event.
    mutating func autoPromptStarted() { autoPromptArmed = false }
}
