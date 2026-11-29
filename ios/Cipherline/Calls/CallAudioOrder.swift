import Foundation

/// ios-calls-3 #5 — the ordering of a CallKit-managed call's audio, as a pure state machine (no AVFoundation, no LiveKit), unit-tested in
/// `CipherlineLogicTests/CallAudioOrderTests.swift` for BOTH orders of "the room connects" and "CallKit activates the session".
///
/// Owner (real iPhone, locked-screen answer): "no audio until I muted and unmuted, then they could hear my mic, and then when I turned
/// on speaker phone I could hear them — when I did this a second time it worked."
///
/// What happens on a push-woken, locked phone (`PushKit -> CallKit report -> answer action -> REST join -> room connect -> didActivate`):
///  - CallKit activates the audio session ONLY after the answer action is fulfilled, and we fulfil it after the REST join. On a locked
///    phone iOS takes a second or more to hand the session over, while the room connect + microphone publish take well under one: so the
///    room usually connects (and asks the audio engine for the microphone and for playout) while the engine is still held off with
///    `setEngineAvailability(.none)`. Those requests are not reliably honoured when the engine is allowed later.
///  - `didActivate` used to reach the room only as a one-shot `NotificationCenter` post, and the room subscribed to it near the END
///    of `connect`: an activation that arrived while connecting was lost (no route re-apply, nothing else).
///  - The second call "worked" because the engine and the session were already warm.
///
/// The rules (every call that CallKit owns):
///  1. The answer / start action configures the session (category + `.voiceChat`) and holds the engine off. If the session is ALREADY
///     active (second call, "End & Accept") it does not hold it off: that would switch off audio that is live.
///  2. `didActivate` is remembered (`activated`), enables the engine, re-applies the route, and — if the room is already connected —
///     retries a microphone that failed to start and arms the watchdog.
///  3. The room connecting is remembered (`connected`); if the session is active by then the engine is enabled and the watchdog armed.
///  4. The watchdog (600 ms, then 1.5 s, at most twice) checks that the engine really runs; if not it cycles the engine, re-asks for the
///     microphone (when the person wants it live) and re-applies the route. A running engine ends it.
///  5. Nothing ever holds the engine off after activation except `didDeactivate` / the call ending.
struct CallAudioOrder {
    enum Event: Equatable {
        case answerAction, startAction
        case didActivate, didDeactivate
        case roomConnected
        case micPublishFailed, micPublished
        case watchdog(engineRunning: Bool)
        case callEnded
    }
    enum Effect: Equatable {
        case configureSession
        /// true = the engine may run (`.default`), false = held off (`.none`).
        case setEngineAvailable(Bool)
        case applyRoute
        /// Ask for the microphone again (publish it / re-run capture) — only when the person wants it live.
        case retryMic
        /// Hold the engine off and allow it again: a clean restart of capture AND playout.
        case cycleEngine
        case armWatchdog(afterMs: Int)
    }

    private(set) var activated = false
    private(set) var connected = false
    private(set) var micPending = false
    private(set) var watchdogsLeft = 0
    static let firstWatchdogMs = 600
    static let nextWatchdogMs = 1500
    static let maxWatchdogs = 2

    mutating func handle(_ e: Event) -> [Effect] {
        switch e {
        case .answerAction, .startAction:
            var out: [Effect] = [.configureSession]
            if !activated { out.append(.setEngineAvailable(false)) }
            return out

        case .didActivate:
            activated = true
            var out: [Effect] = [.configureSession, .setEngineAvailable(true), .applyRoute]
            if connected {
                if micPending { out.append(.retryMic) }
                out += arm()
            }
            return out

        case .didDeactivate:
            activated = false; watchdogsLeft = 0
            return [.setEngineAvailable(false)]

        case .roomConnected:
            connected = true
            var out: [Effect] = [.applyRoute]
            if activated { out.append(.setEngineAvailable(true)); out += arm() }
            return out

        case .micPublishFailed:
            micPending = true
            return (activated && connected) ? [.retryMic] : []

        case .micPublished:
            micPending = false
            return []

        case let .watchdog(running):
            guard activated, connected, watchdogsLeft > 0 else { return [] }
            if running { watchdogsLeft = 0; return [] }
            watchdogsLeft -= 1
            var out: [Effect] = [.cycleEngine, .retryMic, .applyRoute]
            if watchdogsLeft > 0 { out.append(.armWatchdog(afterMs: Self.nextWatchdogMs)) }
            return out

        case .callEnded:
            self = CallAudioOrder()
            return []
        }
    }

    private mutating func arm() -> [Effect] {
        watchdogsLeft = Self.maxWatchdogs
        return [.armWatchdog(afterMs: Self.firstWatchdogMs)]
    }
}
