import AVFoundation
import CallKit
import Combine
import LiveKit
import UIKit

/// CallKit for Cipherline calls: an incoming call rings on the lock screen with the system UI (even from a killed app,
/// via PushKit — `Core/VoipPush.swift`), Answer / End / Mute from the system UI, headset buttons and CarPlay map to
/// `CallManager`, and calls we place show in the system UI too and survive a screen lock.
///
/// One source of truth: when CallKit is enabled EVERY ring (VoIP push, WebSocket, ordinary push) is reported here, keyed by
/// the call id (= the CallKit UUID, the LiveKit room and the REST id); the in-app ring screen and ring sound are not used.
/// Contract and device test script: docs/handoff/ios-voip.md.
///
/// Audio: the audio session is configured/activated ONLY inside CallKit's callbacks. LiveKit's automatic session handling is
/// switched off for CallKit-managed calls and its engine is released only in `didActivate` (the classic "answers but no audio"
/// bug is a session activated too early or never handed over).
@MainActor
final class CallKitBridge: NSObject, ObservableObject, CXProviderDelegate, VoipCallReporter, VoipFollowUp {
    static let shared = CallKitBridge()
    /// Off only for a dev run without CallKit (`CL_DEV_NO_CALLKIT=1`). Everything else rings through the system.
    static var enabled: Bool {
        #if DEBUG
        return DevHooks.env["CL_DEV_NO_CALLKIT"] == nil
        #else
        return true   // ios-round-3: no dev hook names in a Release binary
        #endif
    }
    /// `includesCallsInRecents`: OFF. Desktop and Android keep no system call history of who called whom, and the system
    /// Recents list would sit outside our encrypted storage (privacy-first choice; flip here if the owner wants it).
    static let includesInRecents = false
    /// The ring window when only the engine told us (the server's is 45 s and arrives as `ring_expires_at` with a push).
    static let defaultRingWindow: TimeInterval = 45

    struct Entry {
        var callId: String
        var conversationId: String?
        var callerUserId: String?
        var name: String
        var incoming: Bool
        var video: Bool
        var answered = false
        var connectedReported = false
        var answerAction: CXAnswerCallAction?
        var startAction: CXStartCallAction?
        /// When CallKit's start action for our outgoing call was performed (`CallEndPlan.isSystemRefusal`).
        var startPerformedAt: Date?
        var expiry: Task<Void, Never>?
    }

    let decider = VoipDecider()
    private(set) lazy var handler: VoipPushHandler = {
        let h = VoipPushHandler(decider: decider, reporter: self)
        h.followUp = self
        h.callerName = { VoipNameCache.name(for: $0) }
        return h
    }()
    private let provider: CXProvider
    private let controller = CXCallController()
    private(set) var calls: [UUID: Entry] = [:]
    /// The system UI shows this call (published so the in-app ring screen can stay hidden).
    @Published private(set) var shownCallIds: Set<String> = []
    private var endingLocally = Set<UUID>()
    private var mutingFromSystem = false

    private override init() {
        let c = CXProviderConfiguration()
        // ON (ios-call-pass). A CallKit call that is audio-only gets the system's phone-call proximity behaviour: covering the sensor
        // blanks the screen — on speaker, with the camera on (which then stops), with someone's video on screen (owner report
        // 2026-11-20). `reportMedia` marks the call as video whenever `ProximityPolicy` says the screen must stay on, and a provider
        // that does not support video cannot say that. The system screen's "Video" button this brings back is answered now:
        // it relaunches the app with an INStartCallIntent / INStartVideoCallIntent activity, which `CipherlineApp` hands to
        // `CallManager.systemVideoButton()` (open the call page, turn the camera on where the account and channel allow it).
        c.supportsVideo = true
        c.maximumCallsPerCallGroup = 1
        c.maximumCallGroups = 1
        c.supportedHandleTypes = [.generic]
        c.includesCallsInRecents = Self.includesInRecents
        // "KeysMarkFull": the same mark with a viewBox that holds the WHOLE dome (the in-app "KeysMark" viewBox starts 4 units below the
        // dome's top, so the top edge of the mark is cut off — the owner's "cut off vector").
        if let mark = UIImage(named: "KeysMarkFull") { c.iconTemplateImageData = Self.templatePNG(mark) }
        if Bundle.main.url(forResource: "cl_call_sound", withExtension: "wav") != nil { c.ringtoneSound = "cl_call_sound.wav" }
        provider = CXProvider(configuration: c)
        super.init()
        provider.setDelegate(self, queue: nil)
        // A cheap flag, NOT the database: opening the encrypted store would sit in front of the report (and it cannot open before
        // the first unlock). Unknown (never written, or unreadable before first unlock) counts as signed in — ring, then sort it out.
        decider.isSignedIn = { SignedInFlag.value != false }
    }

    /// Owner rule 2026-11-25: no call sound under Do Not Disturb. CallKit's only ringtone control is `ringtoneSound`, and nil means the
    /// system ringtone, so DND swaps in a bundled silent file. Applied right before every report (the flag changes while the app runs).
    /// LIMITS: CallKit has no vibration control (the system ring-vibration setting still applies), and the ringer switch / Focus modes
    /// are the OS's own.
    private func applyRingtone() {
        let file = CallDnd.ringtone(
            flag: DndFlag.value,
            normalAvailable: Bundle.main.url(forResource: "cl_call_sound", withExtension: "wav") != nil,
            silentAvailable: Bundle.main.url(forResource: "cl_silence", withExtension: "wav") != nil)
        let c = provider.configuration
        guard c.ringtoneSound != file else { return }
        c.ringtoneSound = file
        provider.configuration = c
    }

    /// Touch at launch so the provider (and its delegate) exist before a push or a system action can arrive.
    func start() { _ = provider }

    /// Brand mark -> the 40 x 40 pt template PNG (3x): fitted with padding, eyes knocked out. See `CallKitIcon`.
    private static func templatePNG(_ image: UIImage) -> Data? {
        let n = CallKitIcon.pixels
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = CGFloat(CallKitIcon.scale); fmt.opaque = false
        let raster = UIGraphicsImageRenderer(size: CGSize(width: CallKitIcon.points, height: CallKitIcon.points), format: fmt).image { _ in
            image.draw(in: CallKitIcon.fitRect(for: image.size))
        }
        guard let cg = raster.cgImage else { return nil }
        var px = [UInt8](repeating: 0, count: n * n * 4)
        let ok: Bool = px.withUnsafeMutableBytes { buf in
            guard let ctx = CGContext(data: buf.baseAddress, width: n, height: n, bitsPerComponent: 8, bytesPerRow: n * 4,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            ctx.draw(cg, in: CGRect(x: 0, y: 0, width: n, height: n))
            return true
        }
        guard ok else { return nil }
        CallKitIcon.templateize(rgba: &px)
        let out: CGImage? = px.withUnsafeMutableBytes { buf in
            CGContext(data: buf.baseAddress, width: n, height: n, bitsPerComponent: 8, bytesPerRow: n * 4,
                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?.makeImage()
        }
        return out.flatMap { UIImage(cgImage: $0, scale: CGFloat(CallKitIcon.scale), orientation: .up).pngData() }
    }

    // MARK: PushKit entry (main queue)

    /// `pushRegistry(_:didReceiveIncomingPushWith:)`: report to CallKit before returning, then `completion`.
    func pushReceived(_ dict: [AnyHashable: Any], completion: @escaping () -> Void) {
        guard Self.enabled else {
            // Not our business to ring — but Apple still requires a report for the push we asked to receive.
            handlerDisabled(dict, completion); return
        }
        handler.handle(dict, completion: completion)
    }

    private func handlerDisabled(_ dict: [AnyHashable: Any], _ completion: @escaping () -> Void) {
        let id = (dict["call_id"] as? String).flatMap(UUID.init(uuidString:)) ?? UUID()
        let u = CXCallUpdate(); u.remoteHandle = CXHandle(type: .generic, value: "Cipherline"); u.localizedCallerName = "Cipherline"
        applyRingtone()
        provider.reportNewIncomingCall(with: id, update: u) { [provider] _ in
            provider.reportCall(with: id, endedAt: nil, reason: .unanswered); completion()
        }
    }

    // MARK: VoipCallReporter

    func reportNewIncoming(_ uuid: UUID, info: VoipCallInfo, completion: @escaping (VoipReportResult) -> Void) {
        let u = CXCallUpdate()
        u.remoteHandle = CXHandle(type: .generic, value: info.name)
        u.localizedCallerName = info.name
        u.hasVideo = info.hasVideo
        u.supportsHolding = false
        u.supportsGrouping = false; u.supportsUngrouping = false; u.supportsDTMF = false
        applyRingtone()
        provider.reportNewIncomingCall(with: uuid, update: u) { [weak self] error in
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    #if DEBUG
                    NSLog("callkit: reportNewIncoming -> \(error.map { "error \(($0 as NSError).code)" } ?? "ok")")
                    #endif
                    if let e = error as? CXErrorCodeIncomingCallError, e.code == .callUUIDAlreadyExists { completion(.alreadyExists); return }
                    if error != nil, let self { self.forgetEntry(uuid) } // CallKit refused it: nothing is showing
                    #if DEBUG
                    // DEV (simulator has no ring UI and ends a ringing call by itself): answer it ourselves, through CallKit.
                    if error == nil, DevHooks.env["CL_DEV_AUTOANSWER"] != nil, !ApiEnv.isProd {
                        self?.controller.request(CXTransaction(action: CXAnswerCallAction(call: uuid))) { e in NSLog("callkit: dev answer request -> \(e == nil ? "ok" : "error")") }
                    }
                    #endif
                    completion(error == nil ? .ok : .failed)
                }
            }
        }
        // Book-keeping is synchronous so a second push in the same run loop sees the call.
        if calls[uuid] == nil {
            calls[uuid] = Entry(callId: uuid.uuidString.lowercased(), conversationId: nil, callerUserId: nil, name: info.name, incoming: true, video: info.hasVideo)
            shownCallIds.insert(uuid.uuidString.lowercased())
        }
    }

    func reportEnded(_ uuid: UUID, as reason: VoipEndedAs) {
        let r: CXCallEndedReason
        switch reason {
        case .remoteEnded: r = .remoteEnded
        case .declinedElsewhere: r = .declinedElsewhere
        case .unanswered: r = .unanswered
        case .answeredElsewhere: r = .answeredElsewhere
        case .failed: r = .failed
        }
        #if DEBUG
        NSLog("callkit: reportCall ended reason=\(reason)")
        #endif
        provider.reportCall(with: uuid, endedAt: nil, reason: r)
        forget(uuid)
    }

    func updateCaller(_ uuid: UUID, name: String) {
        guard var e = calls[uuid], e.name != name else { return }
        e.name = name; calls[uuid] = e
        let u = CXCallUpdate(); u.remoteHandle = CXHandle(type: .generic, value: name); u.localizedCallerName = name
        provider.reportCall(with: uuid, updated: u)
    }

    /// Ring timeout at `ring_expires_at`, whatever else happens (the backstop for every lost end push).
    func armExpiry(_ ring: VoipRing) {
        guard var e = calls[ring.uuid] else { return }
        e.conversationId = ring.conversationId; e.callerUserId = ring.callerUserId
        e.expiry?.cancel()
        let wait = max(0, ring.remaining) // a duration from receipt: immune to the wall clock
        let id = ring.uuid
        e.expiry = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
            guard !Task.isCancelled else { return }
            self?.ringExpired(id)
        }
        calls[id] = e
    }

    private func ringExpired(_ id: UUID) {
        guard let e = calls[id], e.incoming, !e.answered else { return }
        reportEnded(id, as: .unanswered)
        decider.markEnded(id)
        CallManager.shared.ringEndedBySystem(callId: e.callId)
    }

    /// Drop the books for a ring CallKit refused (so the in-app ring may show instead).
    private func forgetEntry(_ uuid: UUID) {
        if let e = calls.removeValue(forKey: uuid) { e.expiry?.cancel(); shownCallIds.remove(e.callId) }
    }

    private func forget(_ uuid: UUID) {
        if let e = calls.removeValue(forKey: uuid) {
            e.expiry?.cancel()
            shownCallIds.remove(e.callId)
        }
        decider.markEnded(uuid)
        endingLocally.remove(uuid)
    }

    // MARK: VoipFollowUp (after the report — never in front of it)

    func ringReported(_ ring: VoipRing) {
        // 0xdead10cc: the ring pull is a database window; every connection is closed again before the process may be suspended.
        let window = DbSuspension.openWindow("voip-ring:\(ring.uuid.uuidString)")
        Task { @MainActor in await VoipPush.shared.pullRing(ring); await DbSuspension.closeWindow(window) }
    }

    func endPushed(callId: UUID, live: Bool, reason: VoipEndReason?) {
        let id = callId.uuidString.lowercased()
        // Tell the engine so its ring (and the call row) stop too — after the report, off this run loop.
        Task { @MainActor in
            CallManager.shared.ringEndedBySystem(callId: id)
            Core.shared.engine.handleCallEndPush(callId: id)
        }
    }

    // MARK: engine-originated rings (WebSocket / ordinary push): the same code path, deduped by call id

    /// The core announced a ring. If CallKit already shows it (the VoIP push won the race) just refine the name.
    func engineRing(_ call: IncomingCallFfi) {
        guard Self.enabled, let uuid = UUID(uuidString: call.callId) else { return }
        VoipNameCache.remember(call)
        if var e = calls[uuid] {
            e.conversationId = call.conversationId; e.callerUserId = call.callerUserId; calls[uuid] = e
            if let n = call.callerName { updateCaller(uuid, name: n) }
            return
        }
        let p = VoipPayload(kind: .ring, callId: uuid, conversationId: call.conversationId, callerUserId: call.callerUserId, isGroup: call.isGroup,
                            hasVideo: false, expiresAt: Date().addingTimeInterval(Self.defaultRingWindow))
        guard case let .showRing(ring, _) = decider.decide(p) else { return }
        reportNewIncoming(uuid, info: VoipCallInfo(name: call.callerName ?? VoipPushHandler.fallbackName, hasVideo: false)) { [weak self] r in
            if r == .ok { self?.armExpiry(ring) } else { self?.decider.markEnded(uuid) }
        }
        if var e = calls[uuid] { e.conversationId = call.conversationId; e.callerUserId = call.callerUserId; calls[uuid] = e }
    }

    /// The core stopped a ring we may be showing (`reason` = the core's RingStop string).
    func engineRingStopped(callId: String, reason: String) {
        guard let uuid = UUID(uuidString: callId), let e = calls[uuid], e.incoming, !e.answered else { return }
        let why: VoipEndedAs?
        switch reason {
        case "answered_elsewhere": why = .answeredElsewhere
        case "declined_elsewhere": why = .declinedElsewhere
        case "ended": why = .remoteEnded
        // `timeout` (the core's own 15 s) and our own `dismissed` / `answered` do not end the system ring: it runs to ring_expires_at.
        default: why = nil
        }
        if let why { reportEnded(uuid, as: why) }
    }

    func isShown(_ callId: String) -> Bool { shownCallIds.contains(callId.lowercased()) }

    // MARK: our own calls (outgoing / joined by tapping)

    /// REST start/join succeeded: show it in the system UI (and let CallKit own the audio session).
    func sessionStarted(callId: String, conversationId: String, title: String, video: Bool, answeringIncoming: Bool) {
        guard Self.enabled, let uuid = UUID(uuidString: callId) else { return }
        if answeringIncoming, var e = calls[uuid] {
            e.answered = true; e.expiry?.cancel(); e.expiry = nil; e.conversationId = conversationId; calls[uuid] = e
            if let a = e.answerAction { a.fulfill(); calls[uuid]?.answerAction = nil } // REST join accepted: media is connecting
            return
        }
        guard calls[uuid] == nil else { return }
        calls[uuid] = Entry(callId: callId.lowercased(), conversationId: conversationId, callerUserId: nil, name: title, incoming: false, video: video, answered: true)
        shownCallIds.insert(callId.lowercased())
        let handle = CXHandle(type: .generic, value: title)
        let action = CXStartCallAction(call: uuid, handle: handle)
        action.isVideo = video; action.contactIdentifier = title
        controller.request(CXTransaction(action: action)) { [weak self] err in
            if err != nil { DispatchQueue.main.async { MainActor.assumeIsolated { self?.calls.removeValue(forKey: uuid); self?.shownCallIds.remove(callId.lowercased()) } } }
        }
    }

    /// Answer failed before the REST join succeeded.
    func answerFailed(callId: String) {
        #if DEBUG
        NSLog("callkit: answerFailed")
        #endif
        guard let uuid = UUID(uuidString: callId), var e = calls[uuid] else { return }
        e.answerAction?.fail(); e.answerAction = nil; calls[uuid] = e
        reportEnded(uuid, as: .failed)
    }

    /// LiveKit connected: the outgoing call is now "connected" in the system UI.
    func mediaConnected(callId: String) {
        guard let uuid = UUID(uuidString: callId), var e = calls[uuid], !e.incoming, !e.connectedReported else { return }
        e.connectedReported = true; calls[uuid] = e
        provider.reportOutgoingCall(with: uuid, connectedAt: nil)
    }

    /// The call is over on our side (hang up, leave, failure, remote end): end it in the system UI.
    func callFinished(callId: String) {
        audioEvent(.callEnded)
        guard let uuid = UUID(uuidString: callId), calls[uuid] != nil else { return }
        endingLocally.insert(uuid)
        controller.request(CXTransaction(action: CXEndCallAction(call: uuid))) { [weak self] err in
            if err != nil { DispatchQueue.main.async { MainActor.assumeIsolated { self?.reportEnded(uuid, as: .remoteEnded) } } }
        }
        decider.markEnded(uuid)
    }

    /// ios-call-pass: audio-only (the system may blank the screen at the ear) or video (it never does), from `ProximityPolicy`.
    func reportMedia(callId: String, hasVideo: Bool) {
        guard let uuid = UUID(uuidString: callId), var e = calls[uuid] else { return }
        e.video = hasVideo; calls[uuid] = e
        let u = CXCallUpdate(); u.hasVideo = hasVideo
        provider.reportCall(with: uuid, updated: u)
        NSLog("callkit: reportMedia hasVideo=\(hasVideo)")
    }

    /// The app muted / unmuted itself: keep the system UI in step.
    func appMuted(_ muted: Bool, callId: String) {
        guard !mutingFromSystem, let uuid = UUID(uuidString: callId), calls[uuid] != nil else { return }
        controller.request(CXTransaction(action: CXSetMutedCallAction(call: uuid, muted: muted))) { _ in }
    }

    // MARK: CXProviderDelegate

    nonisolated func providerDidReset(_ provider: CXProvider) {
        Task { @MainActor in
            self.audioEvent(.callEnded)
            for (u, e) in self.calls { e.expiry?.cancel(); self.decider.markEnded(u) }
            self.calls.removeAll(); self.shownCallIds.removeAll()
            CallManager.shared.systemReset()
        }
    }

    nonisolated func provider(_ provider: CXProvider, perform action: CXAnswerCallAction) {
        Task { @MainActor in
            #if DEBUG
            NSLog("callkit: perform AnswerCall known=\(self.calls[action.callUUID] != nil)")
            #endif
            guard var e = self.calls[action.callUUID] else { action.fail(); return }
            e.answerAction = action; self.calls[action.callUUID] = e
            // ios-calls-3 #5: the session is configured HERE (before the join and before CallKit activates it), never left to the room.
            self.audioEvent(.answerAction)
            await CallManager.shared.answerFromCallKit(callId: e.callId, conversationId: e.conversationId, name: e.name)
            // Safety net: if neither the REST join nor its failure reported within 20 s, fail the action (never hang it).
            try? await Task.sleep(nanoseconds: 20_000_000_000)
            if let a = self.calls[action.callUUID]?.answerAction { self.answerFailed(callId: e.callId); _ = a }
        }
    }

    nonisolated func provider(_ provider: CXProvider, perform action: CXStartCallAction) {
        Task { @MainActor in
            // The REST call is already done (we report the call after it). Configure the audio session NOW (CallKit activates it
            // after this action is fulfilled) and tell CallKit we are connecting.
            self.audioEvent(.startAction)
            provider.reportOutgoingCall(with: action.callUUID, startedConnectingAt: nil)
            action.fulfill()
            self.calls[action.callUUID]?.startPerformedAt = Date()
        }
    }

    nonisolated func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
        Task { @MainActor in
            let u = action.callUUID
            let local = self.endingLocally.contains(u)
            #if DEBUG
            NSLog("callkit: perform EndCall local=\(local) known=\(self.calls[u] != nil)")
            #endif
            // The system refusing to host a call WE placed (no in-call UI to host it): not a hang-up. Carry on without CallKit.
            if let e = self.calls[u], !local,
               CallEndPlan.isSystemRefusal(outgoing: !e.incoming, connected: e.connectedReported, sinceStart: e.startPerformedAt.map { Date().timeIntervalSince($0) }) {
                NSLog("callkit: the system ended our outgoing call %.2fs after accepting it, before it connected (it cannot host the call): carrying on without CallKit",
                      Date().timeIntervalSince(e.startPerformedAt ?? Date()))
                self.forget(u)
                action.fulfill()
                CallManager.shared.carryOnWithoutCallKit(callId: e.callId)
                return
            }
            #if DEBUG
            // DEV: the simulator has no ring UI and ends a ringing call by itself; keep it so the answer path can be driven.
            if DevHooks.env["CL_DEV_IGNORE_SYSTEM_END"] != nil, !ApiEnv.isProd, let _ = self.calls[u], !local {
                NSLog("callkit: dev: ignoring the simulator's own EndCall"); action.fulfill(); return
            }
            #endif
            let e = self.calls[u]
            self.forget(u) // first: the manager's own `finish` must not ask CallKit to end it a second time
            action.fulfill()
            if let e, !local { // the system UI / headset / CarPlay ended it
                if e.incoming && !e.answered { await CallManager.shared.declineFromCallKit(callId: e.callId) }
                else { CallManager.shared.leaveFromCallKit(callId: e.callId) }
            }
        }
    }

    nonisolated func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
        Task { @MainActor in
            // Mute from the system screen. On a locked phone the call is still "Securing…" (no room yet): `setMic` would drop it
            // and the mic would go live the moment the call connects while the system button says "muted". So before the room
            // exists the choice is kept as the join intent (applied on connect); once in the call it goes straight to the mic.
            self.mutingFromSystem = true
            CallManager.shared.setMicFromSystem(muted: action.isMuted)
            self.mutingFromSystem = false
            action.fulfill()
        }
    }

    nonisolated func provider(_ provider: CXProvider, perform action: CXSetHeldCallAction) {
        // We never advertise holding (supportsHolding = false): the system offers "End & Accept" for a second call. If one
        // arrives anyway (CarPlay, headset), treat hold as mute and fulfil.
        Task { @MainActor in CallManager.shared.setMic(!action.isOnHold); action.fulfill() }
    }

    nonisolated func provider(_ provider: CXProvider, timedOutPerforming action: CXAction) {
        Task { @MainActor in if let a = action as? CXAnswerCallAction, let e = self.calls[a.callUUID] { self.answerFailed(callId: e.callId) } }
    }

    // MARK: audio session — ONLY CallKit's callbacks turn it on or off

    /// The session for the route (`AudioRoutePolicy`, part D): `.voiceChat` for the earpiece / an external route (receiver reachable, no
    /// `defaultToSpeaker`); `.videoChat` + `defaultToSpeaker` for the loudspeaker (the loud hands-free tuning; `.default` without voice
    /// processing). The explicit `overrideOutputAudioPort` from `CallRoom.applyRoute` stays on top either way.
    @MainActor static func configureSession(_ mode: AudioRoutePolicy.Mode = .voiceChat, mix: Bool? = nil) {
        let s = AVAudioSession.sharedInstance()
        let av: AVAudioSession.Mode = mode == .videoChat ? .videoChat : mode == .default ? .default : .voiceChat
        // ios-share-audio-2: the options come from the tested policy; `.mixWithOthers` while a screen share runs (or after another app interrupted the call).
        let spec = CallSessionPolicy.spec(mode: mode, mixWithOthers: mix ?? CallSessionMix.wanted)
        var opts: AVAudioSession.CategoryOptions = []
        if spec.allowBluetooth { opts.insert(.allowBluetooth) }
        if spec.allowBluetoothA2DP { opts.insert(.allowBluetoothA2DP) }
        if spec.defaultToSpeaker { opts.insert(.defaultToSpeaker) }
        if spec.mixWithOthers { opts.insert(.mixWithOthers) }
        do { try s.setCategory(.playAndRecord, mode: av, options: opts) } catch { NSLog("[route] setCategory(\(mode.rawValue)) FAILED \(error)") }
    }
    /// ios-share-audio-2: CallKit has handed the session over (a recovery may re-activate it only after this).
    var sessionActivated: Bool { audioOrder.activated }
    /// Posted after CallKit activates the session and we configured it: the route override must be applied again.
    static let audioSessionActivated = Notification.Name("cl.callkit.audioSessionActivated")

    nonisolated func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) {
        NSLog("callkit: didActivate audio session")
        Task { @MainActor in self.audioEvent(.didActivate) }
    }

    nonisolated func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) {
        Task { @MainActor in self.audioEvent(.didDeactivate) }
    }

    // MARK: ios-calls-3 #5 — one place that orders the call's audio (`CallAudioOrder`, unit-tested for both orders)

    private var audioOrder = CallAudioOrder()
    private var audioT0 = Date()
    private var watchdogTask: Task<Void, Never>?

    /// Every `[callkit-audio]` line: seconds since the first event of this call + what happened + the session and engine state.
    private func audioLog(_ what: String) {
        let s = AVAudioSession.sharedInstance()
        let t = Date().timeIntervalSince(audioT0)
        NSLog("[callkit-audio] +%.3fs %@ | active=%d connected=%d micPending=%d | cat=%@ mode=%@ out=%@ | engineRunning=%d avail=%@", t, what,
              audioOrder.activated ? 1 : 0, audioOrder.connected ? 1 : 0, audioOrder.micPending ? 1 : 0,
              s.category.rawValue, s.mode.rawValue, s.currentRoute.outputs.first?.portType.rawValue ?? "none",
              AudioManager.shared.isEngineRunning ? 1 : 0, "\(AudioManager.shared.engineAvailability)")
    }

    /// The room tells the machine (connect finished, microphone result, call over).
    func audioEvent(_ e: CallAudioOrder.Event) {
        if case .answerAction = e, !audioOrder.activated { audioT0 = Date() }
        if case .startAction = e, !audioOrder.activated { audioT0 = Date() }
        let effects = audioOrder.handle(e)
        audioLog("event \(e)")
        for fx in effects { perform(fx) }
        if case .callEnded = e { watchdogTask?.cancel(); watchdogTask = nil }
    }

    private func perform(_ fx: CallAudioOrder.Effect) {
        audioLog("  effect \(fx)")
        switch fx {
        case .configureSession:
            // Part D: the mode follows the route (loudspeaker = videoChat); a late configure must never put a loudspeaker call back on voiceChat.
            Self.configureSession(CallManager.shared.activeRoom?.routeMode
                ?? AudioRoutePolicy.decide(userChoice: nil, external: false, voiceProcessing: CallAudio.voiceProcessingWanted).mode)
        case let .setEngineAvailable(on):
            do { try AudioManager.shared.setEngineAvailability(on ? .default : .none) } catch { audioLog("  setEngineAvailability(\(on)) FAILED \(error)") }
        case .applyRoute:
            CallManager.shared.activeRoom?.applyRoute("callkit-audio")
            NotificationCenter.default.post(name: Self.audioSessionActivated, object: nil)
        case .retryMic:
            if let room = CallManager.shared.activeRoom { Task { await room.retryMicAfterAudioActivation() } }
        case .cycleEngine:
            do { try AudioManager.shared.setEngineAvailability(.none); try AudioManager.shared.setEngineAvailability(.default) } catch { audioLog("  cycleEngine FAILED \(error)") }
        case let .armWatchdog(ms):
            watchdogTask?.cancel()
            watchdogTask = Task { [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(ms) * 1_000_000)
                guard !Task.isCancelled, let self else { return }
                self.audioEvent(.watchdog(engineRunning: AudioManager.shared.isEngineRunning))
            }
        }
    }

    /// The system ended our outgoing call and CallKit will never activate the audio session for it: give the session and the engine
    /// back to LiveKit (the path server voice channels and huddles already use). The call itself is untouched.
    func releaseAudioToLiveKit() {
        audioEvent(.callEnded) // the CallKit audio machine is done (also stops its watchdog)
        AudioManager.shared.audioSession.isAutomaticConfigurationEnabled = true
        do { try AudioManager.shared.setEngineAvailability(.default) } catch { audioLog("release to LiveKit: engine availability FAILED \(error)") }
    }

    /// Before connecting a CallKit-managed call: LiveKit must NOT touch the session or start the engine on its own.
    /// A call without CallKit (server voice channels, huddles) keeps LiveKit's automatic handling.
    static func prepareAudio(callKitManaged: Bool) {
        AudioManager.shared.audioSession.isAutomaticConfigurationEnabled = !callKitManaged
        // ios-calls-3 #5: a CallKit-managed call's engine state is the machine's job (answer / start action holds it off ONLY while the
        // session is not active yet). It used to be held off here unconditionally — even with an already-active session.
        if callKitManaged { shared.holdEngineUntilActivated() } else { try? AudioManager.shared.setEngineAvailability(.default) }
    }

    /// Start of a CallKit-managed call (`CallManager.launch`): the engine stays off until CallKit has activated the session, unless it
    /// already did (then switching it off would silence live audio).
    func holdEngineUntilActivated() {
        if !audioOrder.activated {
            audioT0 = Date()
            do { try AudioManager.shared.setEngineAvailability(.none) } catch { audioLog("hold engine off FAILED \(error)") }
        }
        audioLog("hold engine until activated (already active: \(audioOrder.activated))")
    }
}
