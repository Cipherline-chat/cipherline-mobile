/// Which loudspeaker / earpiece the call audio should use. Pure rules (no AVFoundation), unit-tested in
/// `CipherlineLogicTests/AudioRoutePolicyTests.swift`; applied by `CallRoom.applyRoute`.
///
/// Owner decision 2026-11-21 ("Android should start on speaker and then allow for earpiece and I want Apple to be the same way"),
/// superseding "audio calls start on the earpiece". The rule, in one place:
///  - EVERY call (DM audio, DM video, group DM, server voice / Calls channel / huddle) STARTS ON THE LOUDSPEAKER.
///    Video state (own camera, someone's camera / share) and the kind of call no longer change that.
///  - The person's explicit choice (the Speaker button, the route sheet, the system call screen's speaker button) wins until the
///    call ends; nothing flips it back (not mute, not a track published, not a camera on/off, not a reconnect, not an engine
///    restart). Choosing the earpiece clears the loudspeaker override and sticks.
///  - The loudspeaker is ALWAYS an explicit `overrideOutputAudioPort(.speaker)`, and the session MODE follows the route (part D,
///    owner 2026-11-21: "the volume of other people is really quiet"): `.voiceChat` is the RECEIVER's tuning and plays quietly when
///    forced onto the loudspeaker; the loud hands-free tuning is `.videoChat` (what LiveKit's own speaker preset uses, with
///    `.defaultToSpeaker`). So: loudspeaker -> `.videoChat`; earpiece (and a headset / Bluetooth / car that owns the route, unchanged)
///    -> `.voiceChat`, WITHOUT `.defaultToSpeaker`, so the receiver stays selectable. Without Apple voice processing (the person
///    turned noise suppression off and echo cancellation is off) neither chat mode has the compensating loudness stage, so the
///    loudspeaker uses `.default` (media gain), as the SDK's own media presets do.
///  - A headset / AirPods / car is the system's pick: with NO explicit choice we never override it. An explicit "Speaker" beats it
///    for as long as iOS keeps that route; unplugging returns to the last choice (or the default, the loudspeaker).
///  - The screen may blank at the ear only for an audio-only call that is really on the earpiece (`ProximityPolicy`), i.e. after
///    the person chose iPhone.
enum AudioRoutePolicy {
    enum Choice: String { case speaker, earpiece }
    /// The AVAudioSession mode for the route: `.voiceChat` carries the receiver, `.videoChat` is the loud hands-free tuning, `.default` the media gain.
    enum Mode: String { case voiceChat, videoChat, `default` }

    struct Decision: Equatable {
        /// The built-in output the call wants: loudspeaker (true) or earpiece (false).
        let preferSpeaker: Bool
        let mode: Mode
        /// The speaker-tuned session (mode `.videoChat` / `.default` + `defaultToSpeaker`) instead of the receiver one.
        var speakerTuned: Bool { mode != .voiceChat }
        /// Call `overrideOutputAudioPort(.speaker)` (true) or clear any override (false).
        let overrideSpeaker: Bool
    }

    /// `external`: a headset, Bluetooth, AirPlay or car route is connected.
    /// `voiceProcessing`: Apple voice processing (VPIO) is in use (not bypassed).
    static func decide(userChoice: Choice?, external: Bool, voiceProcessing: Bool = true) -> Decision {
        let prefer = userChoice.map { $0 == .speaker } ?? true
        let systemOwnsRoute = external && userChoice == nil
        let loudspeaker = prefer && !systemOwnsRoute
        let mode: Mode = loudspeaker ? (voiceProcessing ? .videoChat : .default) : .voiceChat
        return Decision(preferSpeaker: prefer, mode: mode, overrideSpeaker: loudspeaker)
    }

    enum Output: String { case speaker, earpiece, external, unknown }
    enum ChangeReason: String { case override, categoryChange, newDevice, oldDevice, other }
    enum RouteAction: Equatable { case none, reapply, adopt(Choice) }

    /// What to do when iOS reports a route change. `wantsSpeaker` is what `decide` last asked for; `msSinceOurApply` the time since
    /// WE last touched the route. A built-in output that differs from the wish and arrives as an `override` well after our own
    /// call is the person pressing the speaker button on the system call screen / Control Center: adopt it as their choice
    /// instead of fighting it. Anything else that moved the built-in output (LiveKit's reconfiguration, the engine restarting,
    /// a headset unplugged) is put back.
    static func onRouteChange(output: Output, reason: ChangeReason, wantsSpeaker: Bool, msSinceOurApply: Int, msSinceUserChoice: Int = .max) -> RouteAction {
        switch output {
        case .external, .unknown: return .none
        case .speaker where wantsSpeaker, .earpiece where !wantsSpeaker: return .none
        default: break
        }
        let actualIsSpeaker = output == .speaker
        // ios-route: a tap on our own toggle is never overruled by a late `.override` echo (newer iPhones / LiveKit's async session
        // reconfiguration can deliver it well after 1.5 s, while the route still shows the OLD output): that was read as "the system
        // button" and adopted the stale output as the person's choice, undoing the tap.
        if reason == .override && msSinceOurApply > ownWindowMs && msSinceUserChoice > userChoiceGraceMs { return .adopt(actualIsSpeaker ? .speaker : .earpiece) }
        return .reapply
    }
    static let userChoiceGraceMs = 4000

    /// What the speaker indicator shows: ALWAYS the real output, never the request. `nil` = unknown / transitional (keep what is shown).
    /// `.external` (headset, Bluetooth, car) shows as not-speaker.
    static func indicatorIsSpeaker(output: Output) -> Bool? {
        switch output { case .speaker: return true; case .earpiece, .external: return false; case .unknown: return nil }
    }

    /// What a tap on the speaker toggle chooses, from the REAL route (not the last request or the displayed flag): on the loudspeaker
    /// -> earpiece, on the earpiece -> loudspeaker. With an external / unknown route the toggle falls back to the opposite of the wish.
    static func toggleTarget(actual: Output, wantsSpeaker: Bool) -> Choice {
        switch actual {
        case .speaker: return .earpiece
        case .earpiece: return .speaker
        case .external, .unknown: return wantsSpeaker ? .earpiece : .speaker
        }
    }

    /// Our own `overrideOutputAudioPort` answers with an `.override` notification within this long.
    static let ownWindowMs = 1500
    /// A flapping route must not make us spin: at most this many automatic re-applies per window.
    static let maxReapplies = 4
    static let reapplyWindowMs = 5000
}
