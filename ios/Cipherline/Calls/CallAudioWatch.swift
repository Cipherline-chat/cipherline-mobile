import AVFoundation
import Foundation
import LiveKit

/// Whether the call's session currently asks to mix with other apps. Read by `CallKitBridge.configureSession` (so a late CallKit
/// `didActivate` does not undo it) and by `CallRoom.applyRoute`.
enum CallSessionMix {
    @MainActor static var wanted = false
}

/// The runtime half of `CallAudioRecovery` (ios-share-audio-2): listens for the audio session's interruption / media-services / route
/// notifications for the life of one call, feeds them to the pure state machine and carries out its actions; while a screen share runs it
/// also samples the call's audio state every 3 s into the "Last screen share" record (`ShareDiag`). One per `CallRoom`.
///
/// Written for a real iPhone and compiled on the simulator only: the simulator can post an interruption (the logic is exercised that way)
/// but cannot reproduce another app taking the hardware. Everything it does is idempotent and verified a moment later.
@MainActor
final class CallAudioWatch {
    private weak var call: CallRoom?
    private(set) var state = CallAudioRecovery.State()
    private var observers: [NSObjectProtocol] = []
    private var checkTask: Task<Void, Never>?
    private var tickTask: Task<Void, Never>?
    private var lastEpisodeEnd = Date.distantPast

    init(call: CallRoom) { self.call = call }

    private var callKitManaged: Bool { !AudioManager.shared.audioSession.isAutomaticConfigurationEnabled }

    func start() {
        guard observers.isEmpty else { return }
        // `dev.ios_share_mix` = off turns the mix-while-sharing rule off (an escape hatch for the first real-device test).
        state.proactiveMix = CallAudio.str("dev.ios_share_mix", "on") != "off"
        #if DEBUG
        devScript()
        #endif
        let nc = NotificationCenter.default
        let s = AVAudioSession.sharedInstance()
        observers.append(nc.addObserver(forName: AVAudioSession.interruptionNotification, object: s, queue: .main) { [weak self] n in
            let type = (n.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt).flatMap(AVAudioSession.InterruptionType.init(rawValue:))
            let reason = CallAudioRecovery.InterruptReason.from(raw: n.userInfo?[AVAudioSessionInterruptionReasonKey] as? UInt)
            let opts = (n.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt).map(AVAudioSession.InterruptionOptions.init(rawValue:)) ?? []
            Task { @MainActor in
                switch type {
                case .some(.began): self?.feed(.interruptionBegan(reason))
                case .some(.ended): self?.feed(.interruptionEnded(shouldResume: opts.contains(.shouldResume)))
                default: break
                }
            }
        })
        observers.append(nc.addObserver(forName: AVAudioSession.mediaServicesWereLostNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in self?.feed(.mediaServicesLost) }
        })
        observers.append(nc.addObserver(forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main) { [weak self] _ in
            Task { @MainActor in self?.feed(.mediaServicesReset) }
        })
        observers.append(nc.addObserver(forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main) { [weak self] n in
            let raw = (n.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt).flatMap(AVAudioSession.RouteChangeReason.init(rawValue:))
            let reason: CallAudioRecovery.RouteReason
            switch raw {
            case .some(.newDeviceAvailable): reason = .newDevice
            case .some(.oldDeviceUnavailable): reason = .oldDevice
            case .some(.categoryChange): reason = .categoryChange
            case .some(.override): reason = .override
            case .some(.routeConfigurationChange): reason = .configChange
            case .some(.wakeFromSleep): reason = .wakeFromSleep
            default: reason = .other
            }
            Task { @MainActor in self?.feed(.routeChanged(reason)) }
        })
    }

    #if DEBUG
    /// DEBUG builds only (compiled out of Release, the variable does not exist there either): `SIMCTL_CHILD_CL_DEV_AUDIO_SIM=share` plays a scripted
    /// share + interruption + media-services reset in a live call, through the REAL notifications (the simulator cannot make another app take the audio
    /// hardware; this exercises the observers, the state machine and the recovery actions). Timeline from the call being connected: share on at 3 s,
    /// "another app" interruption began at 6 s, ended at 9 s, media services lost + reset at 14 s, share off at 24 s.
    private func devScript() {
        guard DevHooks.env["CL_DEV_AUDIO_SIM"] == "share" else { return }
        let s = AVAudioSession.sharedInstance()
        func post(_ name: Notification.Name, _ info: [AnyHashable: Any]? = nil) { NotificationCenter.default.post(name: name, object: name == AVAudioSession.interruptionNotification ? s : nil, userInfo: info) }
        Task { @MainActor [weak self] in
            func at(_ sec: Double, _ f: @escaping @MainActor () -> Void) { Task { @MainActor in try? await Task.sleep(nanoseconds: UInt64(sec * 1e9)); f() } }
            at(3) { NSLog("[audio-sim] share on"); self?.sharingChanged(true) }
            at(6) { NSLog("[audio-sim] interruption began"); post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: AVAudioSession.InterruptionType.began.rawValue, AVAudioSessionInterruptionReasonKey: 0 as UInt]) }
            at(9) { NSLog("[audio-sim] interruption ended"); post(AVAudioSession.interruptionNotification, [AVAudioSessionInterruptionTypeKey: AVAudioSession.InterruptionType.ended.rawValue, AVAudioSessionInterruptionOptionKey: AVAudioSession.InterruptionOptions.shouldResume.rawValue]) }
            at(14) { NSLog("[audio-sim] media services lost + reset"); post(AVAudioSession.mediaServicesWereLostNotification); post(AVAudioSession.mediaServicesWereResetNotification) }
            at(24) { NSLog("[audio-sim] share off"); self?.sharingChanged(false) }
        }
    }
    #endif

    func stop() {
        feed(.callEnded)
        for o in observers { NotificationCenter.default.removeObserver(o) }
        observers = []
        checkTask?.cancel(); checkTask = nil
        tickTask?.cancel(); tickTask = nil
        CallSessionMix.wanted = false
        ShareDiag.shared.end()
    }

    /// The share started / stopped (`CallRoom.screenOn`).
    func sharingChanged(_ on: Bool) {
        if on {
            ShareDiag.shared.begin()
            ShareDiag.shared.update { $0.mixOn = self.state.mix }
            startTick()
        } else {
            sample() // the last numbers before the helper is gone
            tickTask?.cancel(); tickTask = nil
        }
        feed(.sharingChanged(on))
        if !on { ShareDiag.shared.end() }
    }

    // MARK: state machine

    private func feed(_ e: CallAudioRecovery.Event) {
        let before = state
        let (next, actions) = CallAudioRecovery.reduce(state, e)
        state = next
        record(e, before: before, after: next)
        for a in actions { perform(a) }
    }

    private func record(_ e: CallAudioRecovery.Event, before: CallAudioRecovery.State, after: CallAudioRecovery.State) {
        ShareDiag.shared.update { r in
            switch e {
            case .interruptionBegan(let why): r.began += 1; r.reasons[why.rawValue, default: 0] += 1
            case .interruptionEnded: r.ended += 1
            case .mediaServicesLost: r.mediaLost += 1
            case .mediaServicesReset: r.mediaReset += 1
            case .routeChanged(let why): r.routeChanges[why.rawValue, default: 0] += 1
            default: break
            }
            r.recoveries = after.recoveries; r.recoveryFailures = after.failures
            if before.mix != after.mix { r.mixChanges += 1 }
            r.mixOn = after.mix
        }
        if before.recovering, !after.recovering { lastEpisodeEnd = Date() }
    }

    private func note(_ s: String) {
        NSLog("[audio-recovery] \(s)")
        ShareDiag.shared.update(s) { _ in }
    }

    private func perform(_ a: CallAudioRecovery.Action) {
        guard let call else { return }
        let s = AVAudioSession.sharedInstance()
        switch a {
        case .log(let m): note(m)

        case .setMix(let on):
            CallSessionMix.wanted = on
            AudioManager.shared.audioSession.isMixWithOthersEnabled = on // the automatic path keeps it on every later engine start
            applyMixOption(on, session: s)
            Self.applyDucking(mix: on)

        case .reconfigureSession:
            if callKitManaged {
                // CallKit owns the session; only the options / mode are ours to restate.
                CallKitBridge.configureSession(call.routeMode)
            } else {
                applyMixOption(CallSessionMix.wanted, session: s)
            }

        case .activateSession:
            // With CallKit, only CallKit's `didActivate` may turn the session on at the START of a call; once it has, re-activating is safe.
            if callKitManaged, !CallKitBridge.shared.sessionActivated { return }
            do {
                try s.setActive(true)
                Self.applyDucking(mix: CallSessionMix.wanted)
                ShareDiag.shared.update("session reactivated") { $0.reactivateOk += 1 }
            } catch {
                // The code only: it is a number (e.g. 561015905 = cannot start playing, 560557684 = cannot interrupt others).
                let code = (error as NSError).code
                NSLog("[audio-recovery] setActive(true) failed code=\(code)")
                ShareDiag.shared.update("session reactivation failed (\(code))") { $0.reactivateFailed += 1 }
            }

        case .cycleEngine:
            if callKitManaged, !CallKitBridge.shared.sessionActivated { return }
            do {
                try AudioManager.shared.setEngineAvailability(.none)
                try AudioManager.shared.setEngineAvailability(.default)
                Self.applyDucking(mix: CallSessionMix.wanted) // a fresh voice-processing unit starts from its own default
                ShareDiag.shared.update("engine restarted") { $0.engineCycles += 1 }
            } catch { note("engine restart failed") }

        case .republishMic:
            ShareDiag.shared.update { $0.micRepublish += 1 }
            Task { @MainActor [weak call] in await call?.restartMicCapture() }

        case .reapplyRoute:
            call.applyRoute("recover")

        case .scheduleCheck(let ms):
            checkTask?.cancel()
            checkTask = Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(ms) * 1_000_000)
                guard !Task.isCancelled, let self else { return }
                self.feed(.checked(self.health()))
            }
        }
    }

    /// ios-share-hear: while mixing, other apps (the app being shared) must not be ducked by the voice-processing unit. Idempotent.
    static func applyDucking(mix: Bool) {
        guard let spec = CallDuckingPolicy.spec(mix: mix) else { return }
        guard #available(iOS 17, *) else { return } // Apple's ducking configuration API starts at iOS 17; older iOS keeps its fixed ducking
        AudioManager.shared.isAdvancedDuckingEnabled = spec.advancedDucking
        AudioManager.shared.duckingLevel = .min
        NSLog("[audio-recovery] other-audio ducking: level=min advanced=\(spec.advancedDucking)")
    }

    /// Put `.mixWithOthers` on / off the live `.playAndRecord` session without touching mode or the other options.
    private func applyMixOption(_ on: Bool, session s: AVAudioSession) {
        guard s.category == .playAndRecord, s.categoryOptions.contains(.mixWithOthers) != on else { return }
        var opts = s.categoryOptions
        if on { opts.insert(.mixWithOthers) } else { opts.remove(.mixWithOthers) }
        do { try s.setCategory(.playAndRecord, mode: s.mode, options: opts) }
        catch { NSLog("[audio-recovery] setCategory(mix=\(on)) failed code=\((error as NSError).code)") }
    }

    // MARK: health + sampling

    private func health() -> CallAudioRecovery.Health {
        guard let call else { return .init(engineExpected: false, engineRunning: false, categoryOk: true) }
        let s = AVAudioSession.sharedInstance()
        let voices = remoteVoiceCount(call)
        let connected = call.phase == .connected
        return .init(engineExpected: connected && (call.micOn || voices > 0),
                     engineRunning: AudioManager.shared.isEngineRunning,
                     categoryOk: !call.micOn || s.category == .playAndRecord)
    }

    private func remoteVoiceCount(_ call: CallRoom) -> Int {
        call.room.remoteParticipants.values.filter { !ShareAudioHelper.isHelper($0.identity?.stringValue) }.reduce(0) { n, p in
            n + (p.audioTracks.contains { $0.source != .screenShareAudio && $0.track != nil } ? 1 : 0)
        }
    }

    private func startTick() {
        tickTask?.cancel()
        tickTask = Task { @MainActor [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                guard !Task.isCancelled else { return }
                self?.sample()
            }
        }
    }

    /// One look at the call's audio during a share (counts only), plus the extension's and the share-audio feeds' numbers.
    func sample() {
        guard let call, ShareDiag.shared.isActive else { return }
        let h = health()
        let voices = remoteVoiceCount(call)
        let micLive = call.micOn && call.room.localParticipant.localAudioTracks.contains { $0.source == .microphone && !$0.isMuted }
        let snap = call.shareAudioSnapshot()
        let ext = UserDefaults(suiteName: SharePreset.appGroup)?.data(forKey: SharePreset.statsKey).flatMap { try? JSONDecoder().decode(ShareExtStats.self, from: $0) }
        ShareDiag.shared.update { r in
            r.samples += 1
            if micLive { r.micLiveSamples += 1 }
            if AudioManager.shared.isEngineRunning { r.engineRunningSamples += 1 }
            if voices > 0 { r.remoteVoiceSamples += 1 }
            r.maxRemoteVoices = max(r.maxRemoteVoices, voices)
            // After the share's own teardown the state reads "pending" again: keep what was decided while it ran.
            if snap.mode != "pending" { r.mode = snap.mode; r.modeReason = snap.reason; r.helperState = snap.helperState }
            r.helperPackets = max(r.helperPackets, snap.helperPackets); r.helperUnreadable = max(r.helperUnreadable, snap.helperUnreadable)
            r.helperSamples = max(r.helperSamples, snap.helperSamples); r.helperDropped = max(r.helperDropped, snap.helperDropped)
            r.helperUnderruns = max(r.helperUnderruns, snap.helperUnderruns)
            r.mixedPackets = max(r.mixedPackets, snap.mixedPackets); r.mixedUnreadable = max(r.mixedUnreadable, snap.mixedUnreadable)
            r.mixedFrames = max(r.mixedFrames, snap.mixedFrames)
            r.tapPackets = max(r.tapPackets, r.helperPackets + r.mixedPackets)
        }
        if let ext, Int64(Date().timeIntervalSince1970 * 1000) - ext.atMs < 60_000 { ShareDiag.shared.applyExtension(ext) }
        // Watchdog while sharing: a stopped engine with no notification (or one we missed) starts a recovery episode, at most every 30 s.
        if !state.recovering, !h.healthy, Date().timeIntervalSince(lastEpisodeEnd) > 30 { feed(.checked(h)) }
    }
}
