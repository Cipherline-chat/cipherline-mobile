import Foundation

/// Call audio that survives another app making sound (ios-share-audio-2). Owner report 2026-11-24 (iPhone, real users): "when iphone
/// user screenshares they have no call audio, we cannot hear them and they cannot hear us, this happens when going into an app with audio".
///
/// What was missing, from the code (not from a device): the call's session is `.playAndRecord` WITHOUT `.mixWithOthers`, so an app that
/// starts playing (the very thing a share is for) takes the audio hardware from the call, iOS posts `AVAudioSession.interruptionNotification`
/// (began) and stops the audio engine; and nothing in the app listened for that notification, for `mediaServicesWereReset`, or checked
/// afterwards that the engine ran again. LiveKit's own session observer only reacts to ENGINE enable / disable, never to a system
/// interruption. When the interrupter keeps playing, "interruption ended" never arrives at all.
///
/// This file is the pure part (Foundation only, unit-tested in `CallAudioRecoveryTests`): which session options a call wants, and the
/// recovery state machine `(state, event) -> (state, actions)`. `CallAudioWatch` (Calls/CallAudioWatch.swift) feeds it the real
/// notifications and carries the actions out.
///
/// Rules, in one place:
///  1. While a screen share is running, the call's session mixes with other apps (`.mixWithOthers`): the shared app's sound and the call
///     coexist, neither interrupts the other. Off again when the share ends (unless rule 2 still holds).
///  2. An interruption by another app (or a suspension) makes mixing STICKY for the rest of the call: the same thing would happen again.
///  3. After ANY interruption ends (whether or not iOS says "should resume": a call must), after a media-services reset and after a route
///     change, the session is reconfigured and reactivated, the engine is cycled if it is not running, the route is re-applied and the
///     microphone re-published if it died. Each attempt is VERIFIED a moment later; failures retry with a growing delay (5 tries), and a
///     call whose interruption never ends is retried too (mixing makes the activation succeed while the other app is still playing).
///  4. Nothing here ever runs while nothing is wrong: a health check that finds the engine running ends the episode.
enum CallSessionPolicy {
    /// Which options the call's session carries (pure mirror of `CallKitBridge.configureSession` / the vendored LiveKit observer).
    struct Spec: Equatable {
        var allowBluetooth: Bool
        var allowBluetoothA2DP: Bool
        var defaultToSpeaker: Bool
        var mixWithOthers: Bool
    }

    static func spec(mode: AudioRoutePolicy.Mode, mixWithOthers: Bool) -> Spec {
        Spec(allowBluetooth: true, allowBluetoothA2DP: true, defaultToSpeaker: mode != .voiceChat, mixWithOthers: mixWithOthers)
    }

    /// Whether the call's session should mix with other apps right now.
    /// `proactive`: mix as soon as a share starts (default); off = only after an interruption showed it is needed.
    static func mixWanted(sharing: Bool, interruptedByOtherApp: Bool, proactive: Bool = true) -> Bool {
        (sharing && proactive) || interruptedByOtherApp
    }
}

/// ios-share-hear: other apps' audio while the call's session mixes with them. `.mixWithOthers` (ios-share-audio-2) lets the shared app and the
/// call coexist, but Apple's voice-processing unit (VPIO, in use whenever echo cancellation / noise suppression is) DUCKS every non-call sound
/// on a mixable session. Before the mix option existed the other app interrupted the call instead, so the ducking never showed: the sharer heard
/// the app at full level (and lost the call). With mixing the app stays up but is turned down. ReplayKit captures app audio BEFORE the system
/// mix, which is why viewers still heard it normally. The cure is to say explicitly, whenever we mix, that other audio must not be ducked.
enum CallDuckingPolicy {
    enum Level: Equatable { case min }
    struct Spec: Equatable {
        var advancedDucking: Bool
        var level: Level
    }
    /// The ducking to apply while the session mixes (nil = mixing is off: leave the SDK's stock setting alone; the other app cannot play over
    /// the call then, it interrupts it). Minimum level, and no "advanced" ducking (which ducks MORE while anyone speaks).
    static func spec(mix: Bool) -> Spec? { mix ? Spec(advancedDucking: false, level: .min) : nil }
}

enum CallAudioRecovery {
    /// Why iOS interrupted the session (`AVAudioSessionInterruptionReasonKey`, iOS 14.5+; the raw values are fixed API).
    enum InterruptReason: String, Equatable {
        case otherApp          // .default (0): another app's audio took the hardware (or a system sound)
        case appSuspended      // .appWasSuspended (1)
        case micMuted          // .builtInMicMuted (2): iPad cover closed
        case routeDisconnected // .routeDisconnected (4, iOS 17)
        case unknown

        static func from(raw: UInt?) -> InterruptReason {
            switch raw { case .some(0): return .otherApp; case .some(1): return .appSuspended; case .some(2): return .micMuted; case .some(4): return .routeDisconnected; default: return .unknown }
        }
        /// Mixing is the cure for these two: someone else is (or was) holding the audio hardware.
        var mixHelps: Bool { self == .otherApp || self == .appSuspended || self == .unknown }
    }

    /// `AVAudioSession.RouteChangeReason`, as far as recovery cares.
    enum RouteReason: String, Equatable { case newDevice, oldDevice, categoryChange, override, configChange, wakeFromSleep, other }

    struct Health: Equatable {
        /// The call is up and should have a running audio engine (connected, and a microphone or a remote voice to carry).
        var engineExpected: Bool
        var engineRunning: Bool
        /// The session's category is still `.playAndRecord`.
        var categoryOk: Bool
        var healthy: Bool { !engineExpected || (engineRunning && categoryOk) }
    }

    struct State: Equatable {
        var sharing = false
        /// An interruption by another app / a suspension happened in this call: keep mixing for the rest of it.
        var stickyMix = false
        var proactiveMix = true
        var interrupted = false
        /// A recovery episode is running (something was wrong, checks are scheduled).
        var recovering = false
        var attempt = 0
        var ended = false
        /// Totals for the diagnostics card.
        var began = 0, endedCount = 0, resets = 0, lost = 0, recoveries = 0, failures = 0
        var mix: Bool { CallSessionPolicy.mixWanted(sharing: sharing, interruptedByOtherApp: stickyMix, proactive: proactiveMix) }
    }

    enum Event: Equatable {
        case interruptionBegan(InterruptReason)
        case interruptionEnded(shouldResume: Bool)
        case mediaServicesLost
        case mediaServicesReset
        case routeChanged(RouteReason)
        case sharingChanged(Bool)
        case checked(Health)
        case callEnded
    }

    enum Action: Equatable {
        /// Make the session's mix option (and the LiveKit observer's flag) match.
        case setMix(Bool)
        /// `setCategory` again (the call's route mode, the current mix option).
        case reconfigureSession
        case activateSession
        /// Stop and restart the audio engine (`setEngineAvailability(.none)` then `.default`).
        case cycleEngine
        /// Re-run the microphone capture (`CallRoom.retryMicAfterAudioActivation`).
        case republishMic
        case reapplyRoute
        /// Read the health in `afterMs` and feed `.checked` back.
        case scheduleCheck(afterMs: Int)
        case log(String)
    }

    static let maxAttempts = 5
    /// Delay before the check that verifies attempt N (1-based): 0.8 s, then 1.5 / 3 / 6 / 10 s.
    static let checkDelaysMs = [800, 1500, 3000, 6000, 10_000]
    /// An interruption that never ends: how long to wait before trying anyway.
    static let neverEndedMs = 1200

    static func reduce(_ s: State, _ e: Event) -> (State, [Action]) {
        var s = s
        if s.ended { return (s, []) }
        switch e {
        case .callEnded:
            s.ended = true; s.recovering = false; s.interrupted = false
            return (s, [.setMix(false)])

        case .sharingChanged(let on):
            let before = s.mix
            s.sharing = on
            var a: [Action] = [.log(on ? "share started" : "share stopped")]
            if s.mix != before {
                a.append(.setMix(s.mix))
                // Changing the options of a live session can make iOS rebuild the voice-processing unit: check the engine afterwards.
                a.append(.scheduleCheck(afterMs: 1500))
            }
            return (s, a)

        case .interruptionBegan(let reason):
            s.began += 1
            s.interrupted = true
            if reason.mixHelps { s.stickyMix = true }
            var a: [Action] = [.log("interruption began (\(reason.rawValue))")]
            if reason.mixHelps { a.append(.setMix(true)) }
            // The end may never come (the other app keeps playing): try anyway once the dust settles.
            s.recovering = true; s.attempt = 0
            a.append(.scheduleCheck(afterMs: neverEndedMs))
            return (s, a)

        case .interruptionEnded(let shouldResume):
            s.endedCount += 1
            s.interrupted = false
            s.recovering = true; s.attempt = 1 // this IS attempt 1
            return (s, [.log("interruption ended (should resume: \(shouldResume))")] + recoverActions(s, attempt: 1) + [.scheduleCheck(afterMs: checkDelaysMs[0])])

        case .mediaServicesLost:
            s.lost += 1
            s.interrupted = true
            s.recovering = true
            // The reset notification follows; if it never does, look anyway.
            return (s, [.log("media services lost"), .scheduleCheck(afterMs: 5000)])

        case .mediaServicesReset:
            s.resets += 1
            s.interrupted = false
            s.recovering = true; s.attempt = 2 // this IS attempt 2 (it already cycles the engine and the microphone)
            // Everything AVFoundation handed out is dead: rebuild from the top, the engine and the microphone included.
            return (s, [.log("media services reset")] + recoverActions(s, attempt: 2) + [.scheduleCheck(afterMs: checkDelaysMs[0])])

        case .routeChanged(let reason):
            if s.recovering { return (s, []) }
            switch reason {
            case .newDevice, .oldDevice, .configChange, .wakeFromSleep: return (s, [.scheduleCheck(afterMs: 1500)])
            default: return (s, [])
            }

        case .checked(let h):
            if h.healthy {
                guard s.recovering else { return (s, []) }
                let wasBad = s.attempt > 0
                s.recovering = false; s.attempt = 0
                if wasBad { s.recoveries += 1 }
                return (s, [.log(wasBad ? "recovered (engine running)" : "checked: healthy")])
            }
            // Unhealthy. First sign of trouble outside an episode starts one.
            if !s.recovering { s.recovering = true; s.attempt = 0 }
            guard s.attempt < maxAttempts else {
                s.recovering = false; s.failures += 1
                return (s, [.log("gave up after \(maxAttempts) attempts: engineRunning=\(h.engineRunning) category=\(h.categoryOk)")])
            }
            s.attempt += 1
            return (s, [.log("unhealthy (engine \(h.engineRunning ? "running" : "stopped"), category \(h.categoryOk ? "ok" : "wrong")): attempt \(s.attempt)")]
                    + recoverActions(s, attempt: s.attempt) + [.scheduleCheck(afterMs: checkDelaysMs[min(s.attempt, checkDelaysMs.count) - 1])])
        }
    }

    /// One recovery attempt. Attempt 1: reconfigure + activate + route. 2: + cycle the engine and re-run the microphone. Later ones the same.
    static func recoverActions(_ s: State, attempt: Int) -> [Action] {
        var a: [Action] = [.setMix(s.mix), .reconfigureSession, .activateSession]
        if attempt >= 2 { a.append(.cycleEngine); a.append(.republishMic) }
        a.append(.reapplyRoute)
        return a
    }
}
