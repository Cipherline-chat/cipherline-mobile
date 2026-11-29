import Combine
import SwiftUI
import UIKit
import LocalAuthentication

// Desktop useScreenLock / ScreenLockSettings / ScreenLockOverlay — the twin of Android ui/ScreenLock.kt.
// A local PIN gate (4 or 6 digits) in desktop's own verifier format (core `screen_lock.rs`). It is a
// screen, not extra encryption. On a phone it also locks after the app has been in the background
// for the chosen time ("As soon as I leave" = -1), hides the app-switcher preview while a lock is
// set, and opens with Face ID / Touch ID when the device offers it (the PIN stays the fallback).
// iOS: built and covered by the CipherlineLogicTests (PIN throttle, decisions); the Face ID / Touch ID path needs a real device.

struct LockSettings {
    var enabled = false
    /// Minutes; 0 = manual only (desktop), -1 = as soon as you leave the app (phone).
    var timeoutMinutes = 5
    var lockOnOsLock = true
    var verifier: String?
    var pinLength = 6
    var biometric = false
}

/// The PIN-attempt throttle (security review L-5; the twin of Android's `PinThrottle`): the failure count and the lockout deadline are
/// PERSISTED, so killing the app is not a fresh set of guesses. The first 5 wrong PINs are free; every wrong PIN after that locks entry for
/// 30 s x 2^(n-5), capped at 1 h. The deadline is on the monotonic uptime clock (a wall-clock change never shortens it); a lockout found after a
/// reboot (uptime went back) or with the boot time moved is restarted in full. Unreadable storage reads as the most cautious state.
/// Written blind (Mac unreachable).
struct PinThrottle: Equatable {
    var failures = 0
    var untilUptime: Double = 0
    var writtenUptime: Double = 0
    var bootWall: Double = 0
    var durationSec: Double = 0

    static let freeAttempts = 5
    static let baseSec = 30.0
    static let maxSec = 3600.0
    static func lockout(for failures: Int) -> Double { failures < freeAttempts ? 0 : min(maxSec, baseSec * pow(2, Double(min(failures - freeAttempts, 12)))) }
    static var uptime: Double { ProcessInfo.processInfo.systemUptime }
    static var bootWallNow: Double { Date().timeIntervalSince1970 - uptime }

    func sameBoot(_ up: Double, _ boot: Double) -> Bool { up >= writtenUptime && abs(boot - bootWall) <= 120 }
    func afterFailure(_ up: Double, _ boot: Double) -> PinThrottle {
        let f = failures + 1, d = PinThrottle.lockout(for: f)
        return PinThrottle(failures: f, untilUptime: d > 0 ? up + d : 0, writtenUptime: up, bootWall: boot, durationSec: d)
    }
    func remaining(_ up: Double, _ boot: Double) -> Double {
        guard untilUptime != 0 else { return 0 }
        return sameBoot(up, boot) ? min(max(untilUptime - up, 0), durationSec) : durationSec
    }
    func reanchored(_ up: Double, _ boot: Double) -> PinThrottle {
        guard untilUptime != 0, !sameBoot(up, boot) else { return self }
        var s = self; s.untilUptime = up + durationSec; s.writtenUptime = up; s.bootWall = boot; return s
    }
    var encoded: String { "\(failures)|\(untilUptime)|\(writtenUptime)|\(bootWall)|\(durationSec)" }
    static func decode(_ t: String?) -> PinThrottle {
        guard let t else { return PinThrottle() }
        let p = t.split(separator: "|", omittingEmptySubsequences: false).map { Double($0) }
        guard p.count == 5, !p.contains(where: { $0 == nil || $0! < 0 || !$0!.isFinite }) else {
            return PinThrottle(failures: freeAttempts, untilUptime: 1, writtenUptime: .greatestFiniteMagnitude, bootWall: -1e12, durationSec: baseSec)
        }
        return PinThrottle(failures: min(Int(p[0]!), 1000), untilUptime: p[1]!, writtenUptime: p[2]!, bootWall: p[3]!, durationSec: min(p[4]!, maxSec))
    }
}

final class ScreenLock: ObservableObject {
    static let shared = ScreenLock()
    private let key = "screenlock.settings"
    private let throttleKey = "screenlock.throttle"
    @Published private(set) var settings = LockSettings()
    /// Session-only: locks on launch when a PIN is set (desktop locks on mount).
    @Published private(set) var locked = false
    /// The stored lock state could not be understood: the app stays covered (L-5, fail closed) rather than silently unlocking.
    @Published private(set) var unreadable = false
    @Published private(set) var lockedOutUntil: Date = .distantPast
    private var throttle = PinThrottle()
    /// The lock state machine (LockLifecycle.swift: the Face ID loop fix). `locked` above is its published mirror.
    private var life = LockLifecycle()
    private func mutate(_ f: (inout LockLifecycle) -> Void) { f(&life); if locked != life.locked { locked = life.locked } }
    /// A message for the lock screen from a prompt it did not start itself (biometrics changed → the toggle was turned off).
    @Published var bioNotice: String?
    /// "Forgot your PIN → Sign out" is running: the lock stays up until the session has really ended (M-1).
    @Published private(set) var signingOut = false
    @Published private(set) var signOutError: String?

    /// Written blind (Mac unreachable). A plain flag, not the lock itself: "a lock was on the last time the real store was readable".
    private static let enabledHint = "screenlock.enabled_hint"
    private static let throttleMirror = "screenlock.throttle_mirror"
    /// A14: the last save of the lock settings did not reach the store, so nothing was changed (the screen says so).
    @Published private(set) var saveFailed = false
    private static let failClosed = LockSettings(enabled: true, timeoutMinutes: -1, lockOnOsLock: true, verifier: nil, pinLength: 6, biometric: false)

    private static func parse(_ raw: String) -> LockSettings? {
        guard let j = (try? JSONSerialization.jsonObject(with: Data(raw.utf8))) as? [String: Any] else { return nil }
        var s = LockSettings()
        let v = j["verifier"] as? [String: Any]
        s.enabled = (j["enabled"] as? Bool ?? false) && v != nil
        s.timeoutMinutes = j["timeoutMinutes"] as? Int ?? 5
        s.lockOnOsLock = j["lockOnOsLock"] as? Bool ?? true
        s.verifier = v.flatMap { try? String(decoding: JSONSerialization.data(withJSONObject: $0), as: UTF8.self) }
        s.pinLength = (j["pinLength"] as? Int) == 4 ? 4 : 6
        s.biometric = j["biometric"] as? Bool ?? false
        return s
    }

    init() {
        reloadFromEngine(sync: false)
        // "Lock when the screen turns off" (Android/desktop lockOnOsLock): the phone locking (protected
        // data going away — needs a device passcode) locks Cipherline too.
        NotificationCenter.default.addObserver(forName: UIApplication.protectedDataWillBecomeUnavailableNotification, object: nil, queue: .main) { [weak self] _ in
            guard let self, self.settings.enabled, self.settings.lockOnOsLock else { return }
            self.lockNow()
        }
    }

    /// (Re)read the lock from whatever engine `Core` holds now (security P-02 / P-03). Fails CLOSED: a store that cannot be read
    /// (`settingChecked` throws), a value that does not parse, or the throwaway engine of a storage problem (an empty store that says
    /// nothing about the lock) all count as "locked" when a lock was ever on. Called at init and again from `Core.adoptOpenedEngine`:
    /// a push-launched boot before first unlock used to leave the lock off for the whole process.
    func reloadFromEngine(sync: Bool = true) {
        var failed = false
        var raw: String?
        if StorageGuard.problem != nil {
            failed = UserDefaults.standard.bool(forKey: Self.enabledHint)
        } else {
            do { raw = try Core.shared.engine.settingChecked(key: key) } catch { failed = true }
        }
        // A14: the failure counter is read with the CHECKED call too. `setting(key:)` turns an unreadable store into "unset" = zero failures, which would hand a
        // guesser a fresh counter exactly when the store is misbehaving; an unreadable counter now fails closed like the lock itself.
        var throttleRaw: String?
        if StorageGuard.problem == nil { do { throttleRaw = try Core.shared.engine.settingChecked(key: throttleKey) } catch { failed = true } }
        let parsed = raw.flatMap { Self.parse($0) }
        if failed || (raw != nil && parsed == nil) {
            unreadable = true
            settings = Self.failClosed
        } else {
            unreadable = false
            settings = parsed ?? LockSettings()
            if StorageGuard.problem == nil { UserDefaults.standard.set(settings.enabled, forKey: Self.enabledHint) }
        }
        let on = settings.enabled
        mutate { if on { $0.lock() } else { $0.unlock() } }
        var loaded = PinThrottle.decode(throttleRaw)
        // A count that could not be written to the store was mirrored (see `store`): the worse of the two wins.
        if let m = UserDefaults.standard.string(forKey: Self.throttleMirror) { let mm = PinThrottle.decode(m); if mm.failures > loaded.failures { loaded = mm } }
        throttle = loaded.reanchored(PinThrottle.uptime, PinThrottle.bootWallNow)
        publishLockout()
        if sync { LockWindow.shared.sync(); Task { @MainActor in Push.shared.refreshCategories() } }
    }

    /// A14: true only when the store accepted the write. The caller keeps the old settings otherwise: a lock that did not save must not show "on".
    private func save() -> Bool {
        var j: [String: Any] = ["enabled": settings.enabled, "timeoutMinutes": settings.timeoutMinutes, "lockOnOsLock": settings.lockOnOsLock, "pinLength": settings.pinLength, "biometric": settings.biometric]
        if let v = settings.verifier, let o = try? JSONSerialization.jsonObject(with: Data(v.utf8)) { j["verifier"] = o } else { j["verifier"] = NSNull() }
        guard let d = try? JSONSerialization.data(withJSONObject: j), (try? Core.shared.engine.setSetting(key: key, value: String(decoding: d, as: UTF8.self))) != nil else { return false }
        if StorageGuard.problem == nil { UserDefaults.standard.set(settings.enabled, forKey: Self.enabledHint) }
        Task { @MainActor in Push.shared.refreshCategories() }   // M-3: Reply / Mark as read / Mute need unlock while Screen Lock is on
        return true
    }
    /// Change the settings and save; when the save fails the old settings are put back, `saveFailed` is set and false comes back.
    @discardableResult func update(_ f: (inout LockSettings) -> Void) -> Bool {
        let old = settings
        f(&settings)
        if save() { if saveFailed { saveFailed = false }; return true }
        settings = old; saveFailed = true
        return false
    }
    struct SaveFailed: Error {}
    func lockNow() { if settings.enabled && settings.verifier != nil { mutate { $0.lock() } } }

    // ios-round-3: these async methods change @Published state after an await. Without @MainActor they resumed on a background
    // executor: "Forgot your PIN → Sign out" DEADLOCKED SwiftUI's update lock on the simulator (stuck on "Signing out…", the
    // session already ended underneath), and a new PIN showed "Off" until the pane was reopened.
    @MainActor func setPin(_ pin: String, length: Int) async throws {
        let v = try await Task.detached { try Core.shared.engine.pinMakeVerifier(pin: pin) }.value
        guard update({ $0.enabled = true; $0.verifier = v; $0.pinLength = length }) else { throw SaveFailed() }
    }
    private func publishLockout() {
        let r = throttle.remaining(PinThrottle.uptime, PinThrottle.bootWallNow)
        lockedOutUntil = r > 0 ? Date().addingTimeInterval(r) : .distantPast
    }
    /// The in-memory counter always applies. When the store refuses the write, a non-zero count is mirrored to UserDefaults so a relaunch cannot reset it.
    private func store(_ t: PinThrottle) {
        throttle = t
        if (try? Core.shared.engine.setSetting(key: throttleKey, value: t.encoded)) != nil { UserDefaults.standard.removeObject(forKey: Self.throttleMirror) }
        else if t.failures > 0 { UserDefaults.standard.set(t.encoded, forKey: Self.throttleMirror) }
        publishLockout()
    }
    private func clearThrottle() { if throttle != PinThrottle() { store(PinThrottle()) } }

    @MainActor func check(_ pin: String) async -> Bool {
        if unreadable { return false }
        guard let v = settings.verifier else { return true }
        return await Task.detached { Core.shared.engine.pinCheck(pin: pin, verifier: v) }.value
    }
    @MainActor func changePin(current: String, new: String, length: Int) async -> Bool {
        saveFailed = false
        guard await check(current) else { return false }
        return (try? await setPin(new, length: length)) != nil
    }
    @MainActor func disable(_ pin: String) async -> Bool {
        saveFailed = false
        guard await check(pin) else { return false }
        // A14: a failed save leaves the lock ON (and says so) rather than showing it off while the store still has it on.
        guard update({ $0.enabled = false; $0.verifier = nil; $0.biometric = false }) else { return false }
        mutate { $0.unlock() }; clearThrottle()
        return true
    }
    /// nil = unlocked, else the message to show.
    @MainActor func unlock(_ pin: String) async -> String? {
        if unreadable { return "Can’t read your lock settings." }
        if throttle.remaining(PinThrottle.uptime, PinThrottle.bootWallNow) > 0 { publishLockout(); return "Too many attempts." }
        if await check(pin) { mutate { $0.unlock() }; clearThrottle(); return nil }
        store(throttle.afterFailure(PinThrottle.uptime, PinThrottle.bootWallNow))
        return "Wrong PIN. Try again."
    }
    func unlockedByBiometric() { mutate { $0.unlock() }; clearThrottle() }
    /// Re-read the stored lock state (the "Try again" on the unreadable screen).
    func retryLoad() {
        guard unreadable else { return }
        // A storage problem (Keychain before first unlock, ...): try to open the real store first, exactly like VoipPush does.
        if StorageGuard.problem != nil, StorageGuard.retry() == nil {
            Core.shared.adoptOpenedEngine()   // re-reads the lock (below)
            NotificationCenter.default.post(name: .clStorageReopened, object: nil)
            return
        }
        reloadFromEngine()
    }

    /// Forgot the PIN (M-1): the lock stays UP while the session is ended and is cleared only once the core reports the account is signed out
    /// (`signedOut()`); a failed sign-out leaves the app locked and says so. There is no window where the unlocked app is usable.
    @MainActor func forgotSignOut() async {
        guard !signingOut else { return }
        signingOut = true; signOutError = nil
        await Core.shared.signOutClearingVoip()
        if !Core.shared.engine.isSignedIn() { signedOut() }
        else { signingOut = false; signOutError = "Couldn’t sign out. Check your connection and try again. Cipherline stays locked." }
    }
    /// The session has ended: now (and only now) the lock can go. Also called from the app root on `.sessionEnded` while a forgot-PIN sign-out runs.
    func signedOut() {
        update { $0.enabled = false; $0.verifier = nil; $0.biometric = false }
        mutate { $0.unlock() }; clearThrottle(); signingOut = false; signOutError = nil
        LockWindow.shared.sync()
    }

    /// `scenePhase == .background` only. (The Face ID sheet makes the scene INACTIVE, never background.)
    func background() {
        let on = settings.enabled && settings.verifier != nil, t = settings.timeoutMinutes
        mutate { $0.enteredBackground(at: Date().timeIntervalSince1970, enabled: on, timeoutMinutes: t) }
    }
    /// `scenePhase == .active`. Locks only after a real background stay of the chosen length; an inactive → active bounce (the Face ID sheet itself)
    /// changes nothing — that bounce re-locking right after a successful scan was the Face ID loop.
    func foreground() {
        let on = settings.enabled && settings.verifier != nil, t = settings.timeoutMinutes
        mutate { $0.becameActive(at: Date().timeIntervalSince1970, enabled: on, timeoutMinutes: t) }
    }

    /// What this phone can do right now, with the right name (Face ID / Touch ID / Optic ID) for the offer copy.
    static func biometricCapability() -> BiometricOfferPlan.Capability {
        let c = LAContext(); var e: NSError?
        if c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &e) {
            switch c.biometryType { case .faceID: return .ready(.faceID); case .touchID: return .ready(.touchID); case .opticID: return .ready(.opticID); default: return .ready(.generic) }
        }
        return (e?.code == LAError.biometryNotEnrolled.rawValue) ? .notEnrolled : .unavailable
    }
    static func biometricAvailable() -> Bool {
        var e: NSError?
        return LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &e)
    }
    private let domainKey = "screenlock.biometric_domain"
    /// The enrolled-biometrics fingerprint at the time the toggle was turned on; a change (a finger or face added or removed) turns the toggle off.
    /// A14: false when the mark could not be saved: the toggle must not turn on without it (it is what notices a finger or face being added).
    private func storeDomainState(_ ctx: LAContext) -> Bool {
        guard let d = ctx.evaluatedPolicyDomainState else { return true }   // no fingerprint available (simulator): nothing to remember
        return (try? Core.shared.engine.setSetting(key: domainKey, value: d.base64EncodedString())) != nil
    }
    private func domainStateChanged(_ ctx: LAContext) -> Bool {
        guard let now = ctx.evaluatedPolicyDomainState?.base64EncodedString() else { return false }
        // Checked read: an unreadable store counts as "changed" (the toggle turns off, the PIN stays), never as "same".
        let saved: String?
        do { saved = try Core.shared.engine.settingChecked(key: domainKey) } catch { return true }
        guard let saved else { return false }
        return now != saved
    }
    /// Turning the toggle on: one real biometric match first (also asks Face ID permission), then remember the enrolment.
    func enableBiometric(_ done: @escaping (Bool) -> Void) {
        let ctx = LAContext()
        ctx.localizedCancelTitle = "Cancel"
        var e: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &e) else { done(false); return }
        ctx.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: "Turn on Face ID or Touch ID for Cipherline") { ok, _ in
            DispatchQueue.main.async {
                if ok { done(self.storeDomainState(ctx) && self.update { $0.biometric = true }) } else { done(false) }
            }
        }
    }
    /// Automatic prompt on the lock screen. Cancel / failure just leaves the PIN pad (and never touches the PIN lockout).
    /// Returns a message when the toggle was turned off because the phone's biometrics changed.
    private var promptInFlight = false
    static let biometricsChangedNotice = "Your phone’s biometrics changed, so Face ID / Touch ID unlock was turned off. Use your PIN."
    /// The lock screen's OWN prompt: at most once per lock event and only while the app is active (`LockLifecycle`). Called when the lock screen
    /// appears and when the app becomes active; a cancelled / failed scan is never re-asked automatically (the "Use Face ID" key asks again).
    func autoPromptIfNeeded(appActive: Bool) {
        guard settings.enabled, settings.biometric, !unreadable,
              life.shouldAutoPrompt(biometricUsable: Self.biometricAvailable(), appActive: appActive, promptInFlight: promptInFlight) else { return }
        mutate { $0.autoPromptStarted() }
        promptBiometric()
    }
    /// One biometric prompt now (the "Use Face ID" key, or `autoPromptIfNeeded`).
    func promptBiometric(onInvalidated: @escaping () -> Void = {}) {
        // One prompt at a time (the lock screen's .task can run twice as the window is rebuilt).
        guard !promptInFlight else { return }
        let ctx = LAContext()
        ctx.localizedCancelTitle = "Use PIN"
        var e: NSError?
        guard ctx.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &e) else { return }
        if domainStateChanged(ctx) { _ = update { $0.biometric = false }; bioNotice = Self.biometricsChangedNotice; onInvalidated(); return }
        promptInFlight = true
        ctx.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: "Unlock Cipherline") { ok, _ in
            // Back on the main thread before any @Published state changes; success unlocks exactly once.
            DispatchQueue.main.async { self.promptInFlight = false; if ok && self.locked { self.unlockedByBiometric() } }
        }
    }
}

/// Over everything: the lock screen, and a blank card while the app is not active so the
/// app-switcher snapshot never shows the chat.
struct ScreenLockOverlay: View {
    @ObservedObject private var lock = ScreenLock.shared
    @Environment(\.scenePhase) private var phase
    var body: some View {
        ZStack {
            if lock.settings.enabled && phase != .active { Cl.Colors.abyss.ignoresSafeArea() }
        }
        // The lock lives in its own window above everything (a sheet or alert presented before the lock cannot cover it).
        .onChange(of: lock.locked) { _ in LockWindow.shared.sync() }
        .onChange(of: lock.settings.enabled) { _ in LockWindow.shared.sync() }
        .onAppear { LockWindow.shared.sync() }
        // Only .background / .active matter: .inactive (the Face ID sheet, Control Centre, a pulled-down notification) is not leaving the app.
        .onChange(of: phase) { p in if p == .background { lock.background() } else if p == .active { lock.foreground(); lock.autoPromptIfNeeded(appActive: true) } }
    }
}

struct LockScreenView: View {
    @ObservedObject private var lock = ScreenLock.shared
    @State private var pin = ""
    @State private var error: String?
    @State private var busy = false
    @State private var forgot = false
    @State private var now = Date()
    private let tick = Timer.publish(every: 0.5, on: .main, in: .common).autoconnect()
    private var cooldown: Int { max(0, Int(lock.lockedOutUntil.timeIntervalSince(now).rounded(.up))) }
    var body: some View {
        let len = lock.settings.pinLength
        let bio = lock.settings.biometric && ScreenLock.biometricAvailable()
        ZStack {
            Cl.Colors.abyss.ignoresSafeArea()
            ScrollView {
                VStack(spacing: 0) {
                    ClIconView(icon: .lock, size: 26, color: Cl.Colors.lume).frame(width: 56, height: 56).background(Circle().fill(Cl.Colors.lume.opacity(0.1)))
                    ClText("Cipherline is locked", Cl.Roles.display).padding(.top, 16)
                    ClText(lock.unreadable ? "Couldn’t read your lock settings, so Cipherline stays locked." : "Enter your PIN to unlock.", Cl.Roles.body, tone: .tertiary).padding(.top, 4).padding(.bottom, lock.unreadable ? 8 : 20)
                    if lock.unreadable { ClButton("Try again", size: .sm) { lock.retryLoad() }.padding(.bottom, 12) }
                    HStack(spacing: 14) {
                        ForEach(0..<len, id: \.self) { i in Circle().fill(i < pin.count ? (error != nil ? Cl.Colors.flash : Cl.Colors.lume) : Cl.Colors.raise).frame(width: 14, height: 14) }
                    }
                    .accessibilityLabel("\(pin.count) of \(len) digits entered")
                    ClText(cooldown > 0 ? "Too many attempts. Try again in \(cooldown)s." : (error ?? " "), Cl.Roles.bodySm, tone: (cooldown > 0 || error != nil) ? .careful : .tertiary).padding(.top, 12).padding(.bottom, 8)
                    PinPad(enabled: !busy && cooldown == 0 && !lock.unreadable && !lock.signingOut, onDigit: press, onBackspace: { if !pin.isEmpty { pin.removeLast(); error = nil } }, bio: bio, onBio: { lock.promptBiometric() })
                    if !forgot {
                        ClButton("Forgot your PIN?", variant: .link, size: .sm) { forgot = true }.padding(.top, 12)
                    } else {
                        ClText("This turns Screen Lock off and signs you out on this device. Nothing else is lost. Sign back in with your account password to pick up where you left off.", Cl.Roles.caption, tone: .secondary).multilineTextAlignment(.center).padding(.top, 14).padding(.bottom, 10)
                        HStack(spacing: 8) {
                            ClButton("Cancel", variant: .ghost, size: .sm) { forgot = false }.disabled(lock.signingOut)
                            ClButton(lock.signingOut ? "Signing out…" : "Sign out", variant: .danger, size: .sm, icon: .signOut) { Task { await lock.forgotSignOut() } }.disabled(lock.signingOut)
                        }
                        if let m = lock.signOutError { ClText(m, Cl.Roles.caption, tone: .careful).multilineTextAlignment(.center).padding(.top, 10) }
                    }
                }
                .padding(.horizontal, 24).padding(.vertical, 16).frame(maxWidth: .infinity)
                .frame(minHeight: UIScreen.main.bounds.height - 120)   // centred like Android; scrolls on big text
            }
        }
        .onReceive(tick) { now = $0 }
        // Asked for as soon as the lock screen exists (gestures-perf: no fixed 350 ms wait; mirrors Android's Activity.onResume request).
        // Once per lock event, and only while the app is active (a lock window built in the background waits for the app to become active, which
        // ScreenLockOverlay reports). Re-appearing never re-asks: that is LockLifecycle's job, not this view's.
        .task { lock.autoPromptIfNeeded(appActive: UIApplication.shared.applicationState == .active) }
        .onReceive(lock.$bioNotice) { n in if let n { error = n; lock.bioNotice = nil } }
        .accessibilityElement(children: .contain).accessibilityLabel("Cipherline is locked")
    }
    private func press(_ d: String) {
        guard !busy, cooldown == 0, pin.count < lock.settings.pinLength else { return }
        error = nil; pin += d
        if pin.count == lock.settings.pinLength {
            let p = pin
            Task {
                busy = true
                let r = await lock.unlock(p)
                busy = false
                if lock.locked { error = r ?? "Wrong PIN. Try again."; pin = "" }
            }
        }
    }
}

/// A phone number pad: 72 pt keys; on a narrow phone they shrink with the width (never under 56 pt)
/// and stay round (usertest3, Android twin: the third column was squeezed into pills).
struct PinPad: View {
    var enabled = true
    let onDigit: (String) -> Void
    let onBackspace: () -> Void
    var bio = false
    var onBio: () -> Void = {}
    private var k: CGFloat { min(72, max(56, (UIScreen.main.bounds.width - 48 - 40) / 3)) }
    var body: some View {
        VStack(spacing: 12) {
            ForEach([["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"]], id: \.self) { r in
                HStack(spacing: 20) { ForEach(r, id: \.self) { d in key(d) { onDigit(d) } } }
            }
            HStack(spacing: 20) {
                if bio {
                    // The phone's own biometric: Face ID's glyph on a Face ID phone, the fingerprint on Touch ID.
                    let face = { let c = LAContext(); _ = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil); return c.biometryType == .faceID }()
                    Button(action: onBio) {
                        Group { if face { Image(systemName: "faceid").font(.system(size: 26, weight: .regular)).foregroundStyle(Cl.Colors.muted) } else { ClIconView(icon: .biometric, size: 24, color: Cl.Colors.muted) } }
                            .frame(width: k, height: k).contentShape(Circle())
                    }
                    .buttonStyle(.plain).accessibilityLabel(face ? "Use Face ID" : "Use Touch ID")
                } else { Color.clear.frame(width: k, height: k) }
                key("0") { onDigit("0") }
                key(nil, icon: .chevronLeft, label: "Delete", always: true) { onBackspace() }
            }
        }
    }
    private func key(_ t: String?, icon: ClIcon? = nil, label: String? = nil, always: Bool = false, _ tap: @escaping () -> Void) -> some View {
        Button(action: tap) {
            ZStack {
                Circle().fill(t != nil ? Cl.Colors.deep : Color.clear).overlay(Circle().stroke(t != nil ? Cl.Colors.border : Color.clear, lineWidth: 1))
                if let t { ClText(t, Cl.Roles.display, tone: enabled ? .body : .tertiary) } else if let icon { ClIconView(icon: icon, size: 24, color: Cl.Colors.muted) }
            }
            .frame(width: k, height: k)
        }
        .buttonStyle(.plain).disabled(!enabled && !always).accessibilityLabel(label ?? t ?? "")
    }
}

// ── Settings card ─────────────────────────────────────────────────────────────────────────────────

struct ScreenLockCard: View {
    @ObservedObject private var lock = ScreenLock.shared
    @State private var flow: PinFlow?
    @State private var suggest: String?
    @State private var bioOffer = false
    @State private var bioNote: String?
    private let timeouts: [SdOption<String>] = [.init(value: "-1", label: "As soon as I leave"), .init(value: "0", label: "Never (manual only)"), .init(value: "1", label: "1 minute"), .init(value: "5", label: "5 minutes"), .init(value: "15", label: "15 minutes"), .init(value: "30", label: "30 minutes"), .init(value: "60", label: "1 hour")]
    var body: some View {
        let s = lock.settings
        SdCard(title: "Screen Lock", info: "A lock screen, not extra encryption: your messages are protected the same way either way.") {
            SdRow(title: "Require a PIN to use Cipherline", value: s.enabled ? "On · \(s.pinLength)-digit PIN" : "Off", icon: .lock, first: true) {
                if s.enabled { ClButton("Turn off", variant: .ghost, size: .sm) { flow = .disable } } else { ClButton("Set up", size: .sm) { flow = .setup(step: "choose", length: 6, first: "") } }
            }
            if s.enabled && bioOffer && BiometricOfferPlan.shouldOffer(pinJustSet: true, capability: ScreenLock.biometricCapability(), alreadyEnabled: s.biometric) {
                VStack(alignment: .leading, spacing: 8) {
                    ClText("Unlock with Face ID or Touch ID instead of typing the PIN? The PIN always stays available.", Cl.Roles.bodySm, tone: .secondary)
                    HStack(spacing: 8) {
                        ClButton("Turn on", size: .sm) { lock.enableBiometric { _ in bioOffer = false } }
                        ClButton("Not now", variant: .ghost, size: .sm) { bioOffer = false }
                    }
                }.padding(.vertical, 8)
            }
            if s.enabled && suggest == "offer" {
                VStack(alignment: .leading, spacing: 8) {
                    ClText("Notifications can still show message text while Cipherline is locked. Hide message previews?", Cl.Roles.bodySm, tone: .secondary)
                    HStack(spacing: 8) {
                        ClButton("Hide previews", size: .sm) { suggest = (try? Core.shared.engine.setSetting(key: "notif.show_preview", value: "hidden")) != nil ? "done" : "failed" }
                        ClButton("Keep as is", variant: .ghost, size: .sm) { suggest = nil }
                    }
                }.padding(.vertical, 8)
            }
            if suggest == "failed" { ClText("Couldn’t save that. Message previews are unchanged.", Cl.Roles.bodySm, tone: .careful).padding(.vertical, 8) }
            if lock.saveFailed { ClText("Couldn’t save your lock settings. Nothing was changed.", Cl.Roles.bodySm, tone: .careful).padding(.vertical, 8) }
            if s.enabled && suggest == "done" { ClText("Message previews hidden. Notifications will say “New message”. Change this any time in Notifications settings.", Cl.Roles.bodySm, tone: .ok).padding(.vertical, 8) }
            if s.enabled {
                SdRow(title: "Change PIN", icon: .key) { ClButton("Change", variant: .ghost, size: .sm) { flow = .change(step: "current", current: "", length: s.pinLength) } }
                if ScreenLock.biometricAvailable() {
                    SdRow(title: "Unlock with Face ID or Touch ID", icon: .shield) { ClToggle(isOn: Binding(get: { s.biometric }, set: { on in if on { lock.enableBiometric { ok in bioNote = ok ? nil : "Couldn’t turn on biometrics." } } else { lock.update { $0.biometric = false }; bioNote = nil } })) }
                    if let n = bioNote { ClText(n, Cl.Roles.bodySm, tone: .careful) }
                } else {
                    // UT-N: the row was simply absent without Face ID / Touch ID set up.
                    SdRow(title: "Unlock with Face ID or Touch ID", note: "Set it up in your iPhone’s Settings first.", icon: .shield, enabled: false) { EmptyView() }
                }
                SdRow(title: "Lock after", icon: .clock, stacked: true) {
                    ClSelect(value: String(s.timeoutMinutes), onChange: { v in lock.update { $0.timeoutMinutes = Int(v) ?? 5 } }, options: timeouts, label: "Lock after", fill: true)
                }
                SdRow(title: "Lock when the screen turns off", icon: .phone) {
                    ClToggle(isOn: Binding(get: { s.lockOnOsLock }, set: { on in lock.update { $0.lockOnOsLock = on } }))
                }
                SdRow(title: "Lock now", icon: .lock) { ClButton("Lock", variant: .ghost, size: .sm) { lock.lockNow() } }
            }
        }
        .sheet(item: $flow) { f in ClPopupHost { PinFlowSheet(start: f) { didSetup in
            flow = nil
            if didSetup { bioOffer = true; let p = Core.shared.engine.setting(key: "notif.show_preview"); suggest = ((p == nil || p == "full") && Core.shared.engine.setting(key: "notif.lock_screen") == "show") ? "offer" : nil }   // B4: with no explicit choice the lock screen already hides content while Screen Lock is on
        } } }
    }
}

enum PinFlow: Identifiable, Equatable {
    case setup(step: String, length: Int, first: String)
    case change(step: String, current: String, length: Int)
    case disable
    var id: String { switch self { case .setup: "setup"; case .change: "change"; case .disable: "disable" } }
}

struct PinFlowSheet: View {
    @State var flow: PinFlow
    let done: (Bool) -> Void
    @ObservedObject private var lock = ScreenLock.shared
    @State private var pin = ""
    @State private var error: String?
    @State private var busy = false
    init(start: PinFlow, done: @escaping (Bool) -> Void) { _flow = State(initialValue: start); self.done = done }
    private var length: Int { switch flow { case let .setup(_, l, _): l; case let .change(_, _, l): l; case .disable: lock.settings.pinLength } }
    private var chooseStep: Bool { switch flow { case let .setup(s, _, _): s == "choose"; case let .change(s, _, _): s == "choose"; default: false } }
    private var title: String {
        switch flow {
        case let .setup(s, l, _): s == "choose" ? "Choose your PIN length" : s == "enter" ? "Choose a \(l)-digit PIN" : "Confirm your PIN"
        case let .change(s, _, l): s == "current" ? "Enter your current PIN" : s == "choose" ? "Choose your PIN length" : "Choose a new \(l)-digit PIN"
        case .disable: "Enter your PIN to turn off Screen Lock"
        }
    }
    var body: some View {
        VStack(spacing: 10) {
            ClText(title, Cl.Roles.title).multilineTextAlignment(.center).padding(.top, 20)
            ClText(chooseStep ? "Four digits is quicker, six is harder to guess." : "Stays on this device.", Cl.Roles.caption, tone: .tertiary).padding(.bottom, 8)
            if chooseStep {
                HStack(spacing: 10) { ClButton("4 digits", variant: .ghost) { choose(4) }; ClButton("6 digits") { choose(6) } }
            } else {
                HStack(spacing: 14) { ForEach(0..<length, id: \.self) { i in Circle().fill(i < pin.count ? Cl.Colors.lume : Cl.Colors.raise).frame(width: 14, height: 14) } }
                ClText(error ?? " ", Cl.Roles.bodySm, tone: .careful).padding(.vertical, 6)
                PinPad(enabled: !busy, onDigit: press, onBackspace: { if !pin.isEmpty { pin.removeLast(); error = nil } })
            }
            ClButton("Cancel", variant: .ghost, size: .sm, enabled: !busy) { done(false) }.padding(.top, 8).padding(.bottom, 12)
        }
        .padding(.horizontal, 20).frame(maxWidth: .infinity)
        .clFitSheet()
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
    private func choose(_ len: Int) {
        switch flow { case let .setup(_, _, f): flow = .setup(step: "enter", length: len, first: f); case let .change(_, c, _): flow = .change(step: "new", current: c, length: len); default: break }
        pin = ""; error = nil
    }
    private func press(_ d: String) {
        guard !busy, pin.count < length else { return }
        error = nil; pin += d
        if pin.count == length { let code = pin; Task { await submit(code) } }
    }
    private func submit(_ code: String) async {
        switch flow {
        case let .setup(step, l, first):
            if step == "enter" { flow = .setup(step: "confirm", length: l, first: code); pin = "" }
            else if code != first { error = "PINs didn’t match. Let’s try again."; flow = .setup(step: "enter", length: l, first: ""); pin = "" }
            else { busy = true; let saved = (try? await lock.setPin(code, length: l)) != nil; busy = false; if saved { done(true) } else { error = "Couldn’t save your PIN. Screen Lock was not changed."; pin = "" } }
        case let .change(step, cur, l):
            if step == "current" { flow = .change(step: "choose", current: code, length: l); pin = "" }
            else { busy = true; let ok = await lock.changePin(current: cur, new: code, length: l); busy = false; if ok { done(false) } else { error = lock.saveFailed ? "Couldn’t save your new PIN. It was not changed." : "Current PIN was incorrect."; flow = .change(step: "current", current: "", length: lock.settings.pinLength); pin = "" } }
        case .disable:
            busy = true; let ok = await lock.disable(code); busy = false
            if ok { done(false) } else { error = lock.saveFailed ? "Couldn’t save that. Screen Lock is still on." : "Wrong PIN."; pin = "" }
        }
    }
}

/// A dedicated UIWindow above alerts: shown while the lock is up, removed when it is not.
final class LockWindow {
    static let shared = LockWindow()
    private var window: UIWindow?
    func sync() {
        let want = ScreenLock.shared.settings.enabled && ScreenLock.shared.locked
        if want, window == nil, let scene = UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).first {
            let w = UIWindow(windowScene: scene)
            w.windowLevel = .alert + 1
            let host = UIHostingController(rootView: LockScreenView())
            host.view.backgroundColor = .clear
            w.rootViewController = host
            w.makeKeyAndVisible()
            window = w
        } else if !want, let w = window {
            w.isHidden = true
            window = nil
        }
    }
}

/// First-run follow-up to a PIN just set: "Unlock with Face ID too?". Same enable path as the Settings toggle (`ScreenLock.enableBiometric`:
/// one real OS biometric match, then the setting is stored). Declining or cancelling leaves the PIN alone.
struct BiometricOfferSheet: View {
    let kind: BiometricOfferPlan.Kind
    let done: () -> Void
    @ObservedObject private var lock = ScreenLock.shared
    @State private var error: String?
    @State private var busy = false
    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ClText("Privacy", Cl.Roles.sectionLabel, tone: .accent, uppercase: true).padding(.top, 20)
            ClText(BiometricOfferPlan.title(kind), Cl.Roles.spaceTitle).accessibilityAddTraits(.isHeader)
            ClText(BiometricOfferPlan.body(kind), Cl.Roles.body, tone: .secondary)
            if let error { ClText(error, Cl.Roles.fieldNote, tone: .careful) }
            ClButton(BiometricOfferPlan.accept(kind), loading: busy, fullWidth: true) {
                busy = true; error = nil
                lock.enableBiometric { ok in busy = false; if ok { done() } else { error = "Couldn’t turn it on. You can try again in Settings." } }
            }.padding(.top, 6)
            ClButton(BiometricOfferPlan.decline, variant: .ghost, enabled: !busy, fullWidth: true, action: done).padding(.bottom, 12)
        }
        .padding(.horizontal, 22).frame(maxWidth: .infinity)
        .clFitSheet()
        .background(Cl.Colors.deep.ignoresSafeArea())
    }
}
