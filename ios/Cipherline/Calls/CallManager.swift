import AVFoundation
import Combine
import Foundation
import SwiftUI

/// The one call this device is in (or ringing for). Mirrors Android `calls/CallManager.kt` and
/// follows docs/handoff/calls-core.md: REST start / accept / join → key gate (fail closed: no
/// key, no connect) → install key → connect LiveKit → report the roster → follow CallKeyChanged.
@MainActor
final class CallManager: ObservableObject {
    static let shared = CallManager()

    /// Where the room comes from. Server calls' key = HKDF over the CHANNEL's Sender Key
    /// (`voiceKeyGate(channel)`; for a Calls call the HUDDLE channel id, never the call id).
    enum Source: Equatable {
        case dm(conversationId: String)
        case huddle(serverId: String?, huddleId: String, callId: String)
        case voice(serverId: String?, channelId: String, sessionId: String)
    }

    enum State {
        case idle
        case ringing(IncomingCallFfi)
        /// REST done; waiting on the room key. `stalled` = "taking longer than usual".
        case securing(title: String, stalled: Bool, source: Source?)
        case inCall(room: CallRoom, title: String, callId: String, source: Source)
    }

    @Published private(set) var state: State = .idle {
        // media-2: a ring or a join pauses any playing video (the call's audio session takes over).
        didSet {
            if case .idle = state {} else { VideoFocus.shared.pauseAll() }
            // 0xdead10cc: a ring, a join or a call keeps the process (and the database it reads: call keys, rosters) running in the
            // background; the lease ends with the call, and a call that ends in the background closes every connection.
            if case .idle = state { DbSuspension.callEnded() } else { DbSuspension.callBegan() }
        }
    }
    @Published var notice: String?
    /// calls-ux-2 (B4): a join that failed or is stuck — the dialog with the reason, Retry and Cancel (Android CallManager.JoinFailure twin).
    struct JoinFailure: Identifiable { let id = UUID(); let message: String; let waitingForKey: Bool; let retry: (() -> Void)? }
    @Published var joinFailure: JoinFailure? { didSet { if joinFailure != nil { ReviewPrompt.noteError() } } }   // rate-the-app: an error dialog in this session blocks the ask
    /// Bounds (Android twin): REST join 20 s, LiveKit connect 15 s (desktop CallPane CONNECT_TIMEOUT_MS), key wait: notice at
    /// 20 s (desktop CALL_KEY_STALL_MS), give up at 60 s.
    static let restJoinSeconds: Double = 20, connectSeconds: Double = 15, keyNoticeSeconds: Double = 20, keyGiveUpSeconds: Double = 60
    static let connectTimeoutMessage = "Couldn't connect — check your network and try again. If you're on a restrictive network (corporate/hotel Wi-Fi, some VPNs), it may be blocking the call's connection."
    static let keyTimeoutMessage = "Couldn't secure the call — its encryption key never reached this phone. Try again, or ask someone in the call to stay in it while you join."
    struct JoinTimeout: LocalizedError { var errorDescription: String? { "timed out" } }
    /// Runs `op`, throwing JoinTimeout after `seconds` (the loser is cancelled).
    static func withTimeout<T>(_ seconds: Double, _ op: @escaping () async throws -> T) async throws -> T {
        try await withThrowingTaskGroup(of: T.self) { g in
            g.addTask { try await op() }
            g.addTask { try await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000)); throw JoinTimeout() }
            defer { g.cancelAll() }
            guard let first = try await g.next() else { throw JoinTimeout() }
            return first
        }
    }
    func dismissJoinFailure() { joinFailure = nil }
    /// DEV ONLY (Android `dev.call_fault_*` twin): `SIMCTL_CHILD_CL_DEV_CALL_FAULT=key|connect|rest` injects a join failure
    /// (key never delivered / LiveKit at an unroutable address / REST join that never answers). Compiled out of Release.
    static var devFault: String? {
        #if DEBUG
        return ApiEnv.isProd ? nil : ProcessInfo.processInfo.environment["CL_DEV_CALL_FAULT"]
        #else
        return nil
        #endif
    }
    /// The call page is folded into the in-app bar (browse while in a call).
    @Published var minimized = false
    @Published private(set) var deafened = false
    /// Moderator state for ME (`call:media_state`): the token / LiveKit enforce it.
    @Published private(set) var serverMuted = false
    @Published private(set) var serverDeafened = false
    /// Listen-only (CONNECT without SPEAK, or a token with no microphone grant): no mic at all.
    @Published private(set) var listenOnly = false
    /// Desktop SoloKickDialog: "You were removed from the call because you were alone…".
    @Published var soloKicked = false
    /// Paid / trial (desktop useSubscription().isPaid) — the UX mirror for camera; refreshed from
    /// `GET /billing/status` at start and on every call (nothing else refreshed it, so a trial
    /// account was told video is Pro-only). The LiveKit token still enforces it.
    @Published private(set) var paid = false
    /// "Leave Current Call?" — what the person tapped while already in a call.
    @Published var switchPrompt: (String, () -> Void)?
    private var session: CallSessionFfi?
    /// The call id the system's Answer button asked for, until its REST join reports back.
    fileprivate var answeringCallId: String?
    private var task: Task<Void, Never>?
    /// A join attempt (REST → key → connect) is running. A `securing` state with no running attempt can never finish (ghost-call-confirm).
    private var attemptRunning = false
    private var attemptGen = 0
    /// Runs one join attempt as the current `task`, tracking whether it is still alive.
    private func startAttempt(_ body: @escaping () async -> Void) {
        attemptGen += 1
        let gen = attemptGen
        attemptRunning = true
        task = Task { [weak self] in
            await body()
            guard let self, attemptGen == gen else { return }
            attemptRunning = false
        }
    }
    /// A second call ringing while this device is in one.
    @Published var waiting: IncomingCallFfi?
    /// This device placed the call (ringback plays); false when joining a live call or answering.
    fileprivate(set) var startedByMe = false
    private var cues: Task<Void, Never>?
    private var bag = Set<AnyCancellable>()
    private var awakeBag = Set<AnyCancellable>()

    /// Keep the screen on while anyone's video or a screen share is visible in the call (Android parity); off otherwise and on leave.
    /// The call page is on screen (CallView appears / disappears): minimised to the pill = no video shown = may sleep.
    @Published var callPageVisible = false
    private func trackAwake(_ room: CallRoom) {
        awakeBag.removeAll()
        room.$tiles.combineLatest($callPageVisible).receive(on: DispatchQueue.main).sink { tiles, visible in
            // Any camera (yours too) or watched share on the call PAGE = keep awake; audio-only, minimised or left lets the
            // phone sleep (Android twin, call-layouts: view-level keepScreenOn on the call page).
            let on = visible && tiles.contains { $0.camera != nil || $0.screen != nil }
            if UIApplication.shared.isIdleTimerDisabled != on { UIApplication.shared.isIdleTimerDisabled = on }
            // ios-call-pass: PiP is gated by the CALL's state, not by the call page's lifetime (a minimised page stopped updating
            // the window's gate, so a picture that ended while minimised still armed a black window on leaving the app).
        }.store(in: &awakeBag)
        trackDevice(room)
        trackPip(room)
    }

    // MARK: ios-call-2 #6 / #7 — who PiP shows (PipSelector) and the camera while the app is in the background

    private let pipSel = PipSelector()
    private var pipTimer: Timer?
    private var pipShown: String?
    private var lifecycle: [NSObjectProtocol] = []

    private func trackPip(_ room: CallRoom) {
        pipSel.reset(); pipShown = nil
        room.$tiles.receive(on: DispatchQueue.main).sink { [weak self] _ in self?.updatePip() }.store(in: &awakeBag)
        // The 1-second speaking rule crosses its threshold without any tile change: re-judge four times a second.
        pipTimer?.invalidate()
        pipTimer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in MainActor.assumeIsolated { self?.updatePip() } }
        if lifecycle.isEmpty {
            let nc = NotificationCenter.default
            lifecycle = [
                nc.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
                    // PiP starts as the app leaves; give it a moment to report before deciding about the camera.
                    DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { MainActor.assumeIsolated { self?.backgroundCameraCheck() } }
                },
                nc.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
                    MainActor.assumeIsolated { self?.foregroundCameraResume() }
                },
            ]
        }
    }

    /// Re-run the PiP choice from the room's tiles (remote cameras + watched remote shares only).
    func updatePip() {
        guard case let .inCall(room, _, _, _) = state else { return }
        // The call's stable order (roster order), each person's watched share before their camera.
        let remotes = rosterOrder(room.tiles.filter { !$0.isLocal })
        var cands: [PipSelector.Candidate] = []
        for t in remotes {
            if t.screen != nil { cands.append(.init(owner: t.id, kind: .share)) }
            if t.camera != nil { cands.append(.init(owner: t.id, kind: .camera)) }
        }
        let speaking = Set(remotes.filter { $0.speaking && !$0.micMuted }.map(\.id))
        let spoke = Dictionary(remotes.map { ($0.id, $0.lastSpokeAt) }, uniquingKeysWith: { a, _ in a })
        let pick = pipSel.update(cands, speaking: speaking, now: Int64(Date().timeIntervalSince1970 * 1000), spoke: spoke)
        let key = pick?.key
        let isShare = pick?.kind == .share
        let tile = pick.flatMap { p in remotes.first { $0.id == p.owner } }
        let track = isShare ? tile?.screen : tile?.camera
        CallPip.shared.follow(track, isShare: isShare)
        // Part C: only REMOTE pictures count (own camera / own share / unwatched share / share-audio helper never do).
        let counts = PipGate.remotePictures(room.tiles.map { PipGate.TileFact(id: $0.id, isLocal: $0.isLocal, cameraDelivering: $0.camera != nil, watchedShare: $0.screen != nil) })
        CallPip.shared.setCallFacts(remoteCameras: counts.cameras, watchedShares: counts.shares)
        if key != pipShown {
            pipShown = key
            NSLog("[pip] pick \(key.map { String($0.suffix(12)) } ?? "none") of \(cands.count)")
            CallPip.shared.describe(name: track != nil ? tile?.name : nil)
            room.setPipVideo(tile?.id) // big calls only feed on-page tiles: the PiP person keeps receiving
        }
    }

    /// PiP opened / closed (CallPip delegate). Closed while we are still in the background = the camera may no longer run.
    func pipChanged() {
        if UIApplication.shared.applicationState == .background { backgroundCameraCheck() }
    }

    /// #7: in the background iOS lets the camera run only while a video-call PiP window shows (multitasking camera access). With
    /// no window it would freeze on the last frame for everyone: say "camera off" to the call instead, and come back on return.
    private func backgroundCameraCheck() {
        guard case let .inCall(room, _, _, _) = state, UIApplication.shared.applicationState == .background else { return }
        let keep = CallPip.shared.active && room.cameraMultitasking
        NSLog("[cam] background: pip=\(CallPip.shared.active) multitasking=\(room.cameraMultitasking) camera=\(room.cameraOn) -> \(keep ? "keep" : "pause")")
        if !keep { Task { await room.pauseCameraForBackground() } }
    }

    private func foregroundCameraResume() {
        guard case let .inCall(room, _, _, _) = state else { return }
        Task { await room.resumeCameraAfterBackground() }
    }

    /// ios-call-pass (owner: covering the screen blanked it and stopped the camera): the proximity sensor and CallKit's
    /// audio/video flag follow `ProximityPolicy` on every route / camera / share / remote-video change.
    private var lastHasVideo: Bool?
    private func trackDevice(_ room: CallRoom) {
        lastHasVideo = nil
        room.$tiles.combineLatest(room.$actualRoute, room.$cameraOn, room.$screenOn).receive(on: DispatchQueue.main).sink { [weak self] tiles, route, cam, scr in
            let remoteVideo = tiles.contains { !$0.isLocal && ($0.hasCamera || $0.sharing || $0.camera != nil || $0.screen != nil) }
            let blank = ProximityPolicy.mayBlank(route: route, ownCamera: cam, ownShare: scr, remoteVideo: remoteVideo)
            if UIDevice.current.isProximityMonitoringEnabled != blank { UIDevice.current.isProximityMonitoringEnabled = blank }
            let hasVideo = ProximityPolicy.callKitHasVideo(mayBlank: blank)
            if let self, self.lastHasVideo != hasVideo, let id = self.session?.callId {
                self.lastHasVideo = hasVideo
                CallKitBridge.shared.reportMedia(callId: id, hasVideo: hasVideo)
            }
        }.store(in: &awakeBag)
    }
    private var started = false

    /// The room of the call this phone is in (nil otherwise) — for the CallKit audio machine (ios-calls-3 #5).
    var activeRoom: CallRoom? { if case let .inCall(room, _, _, _) = state { return room }; return nil }

    var core: ClEngine { Core.shared.engine }

    func start() {
        guard !started else { return }
        started = true
        paid = core.isPaid()
        refreshPaid()
        Core.shared.events.receive(on: DispatchQueue.main).sink { [weak self] e in self?.on(e) }.store(in: &bag)
        // A ring the core is already holding (the app was opened from the call notification).
        if case .idle = state, let call = core.incomingCalls().first { state = .ringing(call) }
    }

    func refreshPaid() {
        let c = core
        Task { if let p = try? await c.refreshEntitlements() { paid = p } }
    }

    var activeSource: Source? {
        switch state {
        case let .inCall(_, _, _, src): return src
        case let .securing(_, _, src): return src
        default: return nil
        }
    }

    /// True while this device is in a call under that channel (voice channel or a Calls-channel call).
    func isMyCallChannel(_ channelId: String) -> Bool {
        guard case .inCall = state else { return false }
        switch activeSource {
        case let .huddle(_, huddleId, _): return huddleId == channelId
        case let .voice(_, cid, _): return cid == channelId
        default: return false
        }
    }

    private func on(_ e: EngineEventFfi) {
        switch e {
        case let .incomingCall(call):
            switch state {
            case .idle:
                state = .ringing(call)
                // CallKit is the one ring (system UI + its ringtone); the in-app ring only when it cannot show the call.
                if CallKitBridge.enabled { CallKitBridge.shared.engineRing(call) }
                else if Push.shared.foreground { CallSounds.startRing() } // in the app: the looping ring (call_sound.wav)
            default:
                waiting = call // busy: keep ringing over the active call (desktop); Accept asks to switch
                if CallKitBridge.enabled { CallKitBridge.shared.engineRing(call) }
            }
        case let .callRingStopped(callId, _), let .callAnsweredElsewhere(callId):
            if case let .callRingStopped(_, why) = e { CallKitBridge.shared.engineRingStopped(callId: callId, reason: why) }
            if case .callAnsweredElsewhere = e { CallKitBridge.shared.engineRingStopped(callId: callId, reason: "answered_elsewhere") }
            CallSounds.stopRing()
            if case let .ringing(c) = state, c.callId == callId { state = .idle; if case .callRingStopped = e { CallSounds.play(.callEnded) } }
            if waiting?.callId == callId { waiting = nil }
            Push.shared.clearCallBanner(callId)
        case let .callEnded(callId):
            CallKitBridge.shared.engineRingStopped(callId: callId, reason: "ended")
            if session?.callId == callId { CallSounds.play(.callEnded); finish(nil, normalEnd: true) }
        case let .callSoloKick(callId):
            if session?.callId == callId { finish(nil); soloKicked = true }
        case let .callKeyChanged(conversationId, callId, _):
            if case let .inCall(room, _, id, _) = state, id == callId, let k = core.callKey(conversationId: conversationId, callId: callId), let raw = Data(base64Encoded: k.keyB64) {
                room.setKey(raw, ringIndex: Int32(k.ringIndex))
            }
        case let .callMediaState(channelId, callId, userId, _, _, _, _, sMuted, sDeafened):
            guard userId == core.userId() else { break }
            let mine: Bool
            switch activeSource {
            case let .huddle(_, _, c): mine = callId == c
            case let .voice(_, ch, _): mine = channelId == ch
            default: mine = false
            }
            if mine {
                let wasServerDeaf = serverDeafened
                serverMuted = sMuted; serverDeafened = sDeafened
                // Desktop localServerDeafen: a moderator deafen silences other people's MICROPHONES only (share audio and
                // video keep playing) and is NOT a self-deafen; the mic is revoked by the token.
                if case let .inCall(room, _, _, _) = state {
                    room.setServerDeafened(sDeafened)
                    if sDeafened { Task { await room.setMic(false); report() } }
                    else if wasServerDeaf && !deafened && !wasMutedBeforeDeafen && !sMuted && !listenOnly && !CallAudio.pttEnabled { Task { await room.setMic(true); report() } }
                }
            }
        case let .callForceMove(mv):
            onForceMove(mv)
        case let .callForceDisconnect(callId, channelId, title, msg):
            var inIt = false
            if case let .huddle(_, _, c) = activeSource { inIt = c == callId }
            if case let .voice(_, ch, _) = activeSource { inIt = ch == channelId }
            // No leave request: the server already removed us.
            if inIt { finish("\(title): \(msg)") }
        case let .voiceStateChanged(channelId):
            // calls-3 (#4, Android twin): "End call for everyone" deletes the call row only (the LiveKit room stays open), so a call
            // that vanished from its Calls channel was ended — confirm with the server, then leave.
            checkHuddleEnded(channelId)
        case .sessionEnded:
            SignedInFlag.set(false)
            VoipNameCache.clear() // the next account must not ring as the previous one's contacts
        case .conversationsChanged:
            Task { await VoipNameCache.refresh() }
        default: break
        }
    }

    /// Call button in a DM / group header. Joins the live call if there is one (desktop Join Call).
    func start(conversationId: String, title: String, video: Bool) {
        guardSwitch(title) { [self] in
            startedByMe = false
            launch(title: title, video: video) { [core] in
                if let live = try? await core.conversationActiveCall(conversationId: conversationId), live.active {
                    return try await core.callJoin(conversationId: conversationId, callId: live.callId)
                }
                await MainActor.run { CallManager.shared.startedByMe = true }
                return try await core.callStart(conversationId: conversationId)
            }
        }
    }

    func accept(_ call: IncomingCallFfi) {
        Push.shared.clearCallBanner(call.callId)
        CallSounds.stopRing()
        startedByMe = false
        switch state {
        case .inCall, .securing:
            // "Leave Current Call?" (desktop) — only when that call is really live — then take the new one.
            guardSwitch(call.callerName ?? "Call") { [self] in
                waiting = nil
                launch(title: call.callerName ?? "Call", video: false) { [core] in try await core.callAccept(callId: call.callId) }
            }
            return
        default: break
        }
        launch(title: call.callerName ?? "Call", video: false) { [core] in try await core.callAccept(callId: call.callId) }
    }

    func decline(_ call: IncomingCallFfi) {
        Push.shared.clearCallBanner(call.callId)
        CallSounds.stopRing()
        // The in-app Decline: tell the server so this account's other devices stop ringing, and take the system ring down.
        Task { try? await core.callDecline(callId: call.callId) }
        CallKitBridge.shared.callFinished(callId: call.callId)
        core.callDismiss(callId: call.callId)
        if waiting?.callId == call.callId { waiting = nil; return }
        state = .idle
    }

    // MARK: CallKit entry points (the system UI, headset buttons and CarPlay)

    /// Answer from the system UI. The ring may come from a push on a cold start: pull first (bounded) so the ring's
    /// conversation and the caller's `call_key` are here, then join through the ordinary path — which waits for the key and
    /// never connects media without it.
    func answerFromCallKit(callId: String, conversationId: String?, name: String) async {
        let bridge = CallKitBridge.shared
        var conv = conversationId, title = name
        let engine = core
        if let call = await Cipherline.withTimeout(seconds: 8, { await engine.handleCallPush(callId: callId) }) ?? nil {
            conv = call.conversationId
            if let n = call.callerName { title = n }
        }
        #if DEBUG
        NSLog("callkit: answerFromCallKit conv=\(conv != nil) state=\(state)")
        #endif
        guard let conv else { bridge.answerFailed(callId: callId); return }
        switch state { case .inCall, .securing: leave(); default: break } // "End & Accept"
        Push.shared.clearCallBanner(callId)
        CallSounds.stopRing()
        startedByMe = false
        answeringCallId = callId
        state = .idle
        launch(title: title, video: false) { [core] in try await core.callJoin(conversationId: conv, callId: callId) }
        if case .idle = state { answeringCallId = nil; bridge.answerFailed(callId: callId) } // launch refused (cooldown)
    }

    /// Decline from the system UI before answering: tell the server (other devices stop ringing) and clear the ring.
    func declineFromCallKit(callId: String) async {
        Push.shared.clearCallBanner(callId)
        CallSounds.stopRing()
        let engine = core
        _ = try? await engine.callDecline(callId: callId)
        engine.callDismiss(callId: callId)
        if case let .ringing(c) = state, c.callId == callId { state = .idle }
        if waiting?.callId == callId { waiting = nil }
    }

    /// CallKit's End for an answered call. A call this device is in = a deliberate hang-up (ONE leave, `leave()`); an end for a call
    /// it is not in (another device took it over, or the app already tore it down) touches nothing: no leave, and the call
    /// this device IS in (if any, a different one) is not hung up by a stale system entry.
    func leaveFromCallKit(callId: String) {
        if case .idle = state { return }
        let mine = activeCoreId.map { $0.lowercased() == callId.lowercased() } ?? true // nil: still connecting, nothing sent yet — the attempt is ours to cancel
        guard CallEndPlan.callKitEnd(appIsInThatCall: mine).sendLeave else {
            NSLog("callkit: End for a call this device is not in — local only, no leave")
            return
        }
        leave()
    }

    /// The system ring ended on its own clock (`ring_expires_at`) or by an end push: clear any in-app ring state.
    func ringEndedBySystem(callId: String) {
        CallSounds.stopRing()
        Push.shared.clearCallBanner(callId)
        if case let .ringing(c) = state, c.callId == callId { state = .idle }
        if waiting?.callId == callId { waiting = nil }
        core.callDismiss(callId: callId)
    }

    /// The system ended the outgoing call this phone just placed before it connected, because it cannot host it (`CallEndPlan.isSystemRefusal`).
    /// That is not a hang-up: nothing is sent, the call and its end-to-end key are untouched. CallKit is gone for this call, so LiveKit
    /// takes the audio session back and the microphone is asked for again; the in-app Leave button ends it as always.
    func carryOnWithoutCallKit(callId: String) {
        guard session?.callId.lowercased() == callId.lowercased() else { return }
        CallKitBridge.shared.releaseAudioToLiveKit()
        if case let .inCall(room, _, _, _) = state {
            room.applyRoute("no-callkit")
            Task { await room.retryMicAfterAudioActivation() }
        }
    }

    /// CallKit reset (the system tore everything down).
    func systemReset() {
        if case .idle = state { return }
        finish(nil)
    }

    // MARK: server calls

    /// lane annotation: server channels ask ANNOTATE (desktop SidebarConference); unknown = allowed, like desktop.
    private func annotCanRequest(_ s: ServerSession) -> Bool {
        switch s.source {
        case let .huddle(serverId, huddleId, _): return serverId.map { core.annotCanRequestIn(serverId: $0, channelId: huddleId) } ?? true
        case let .voice(serverId, channelId, _): return serverId.map { core.annotCanRequestIn(serverId: $0, channelId: channelId) } ?? true
        default: return true
        }
    }
    private struct ServerSession { let source: Source; let roomId: String; let title: String; let url: String; let token: String; let keyChannel: String }

    /// "+" on a Calls channel: start a new call and join it.
    func startHuddle(serverId: String?, huddleId: String, channelName: String) {
        guardSwitch(channelName) { [self] in
            launchServer(title: channelName, pending: .huddle(serverId: serverId, huddleId: huddleId, callId: "")) { [core] in
                let s = try await core.huddleSpawn(huddleId: huddleId)
                return ServerSession(source: .huddle(serverId: s.serverId ?? serverId, huddleId: s.huddleId, callId: s.callId), roomId: s.callId,
                                     title: s.name.isEmpty ? channelName : s.name, url: s.livekitUrl, token: s.livekitToken, keyChannel: s.huddleId)
            }
        }
    }

    func joinHuddle(serverId: String?, huddleId: String, callId: String, title: String) {
        if case let .huddle(_, _, c) = activeSource, c == callId { minimized = false; return }
        guardSwitch(title) { [self] in
            launchServer(title: title, pending: .huddle(serverId: serverId, huddleId: huddleId, callId: callId)) { [core] in
                let s = try await core.huddleJoin(callId: callId)
                return ServerSession(source: .huddle(serverId: s.serverId ?? serverId, huddleId: s.huddleId, callId: s.callId), roomId: s.callId,
                                     title: s.name.isEmpty ? title : s.name, url: s.livekitUrl, token: s.livekitToken, keyChannel: s.huddleId)
            }
        }
    }

    func joinVoice(serverId: String?, channelId: String, name: String) {
        if case let .voice(_, ch, _) = activeSource, ch == channelId { minimized = false; return }
        guardSwitch(name) { [self] in
            launchServer(title: name, pending: .voice(serverId: serverId, channelId: channelId, sessionId: "")) { [core] in
                let s = try await core.voiceJoin(channelId: channelId)
                return ServerSession(source: .voice(serverId: serverId, channelId: channelId, sessionId: s.sessionId), roomId: s.sessionId,
                                     title: name, url: s.livekitUrl, token: s.livekitToken, keyChannel: channelId)
            }
        }
    }

    /// Already in a call: ask first (desktop "Leave Current Call?"), then leave it deliberately — but only when this phone really IS in a
    /// live call (ghost-call-confirm). A state nothing backs (a dead join attempt, an ended room) or whose call the server says is over
    /// is torn down here and the new call just goes ahead; an unreachable server means "unknown", which still asks.
    private func guardSwitch(_ target: String, _ go: @escaping () -> Void) {
        switch state { case .inCall, .securing: break; default: go(); return }
        guard isBacked else {
            NSLog("CallManager: stale call state with nothing behind it: reset instead of asking")
            leaveServerCallQuietly(); finish(nil); go(); return
        }
        let snapshot = stateToken
        Task { @MainActor in
            let alive = await Cipherline.withTimeout(seconds: CallLiveness.serverCheckSeconds) { await self.serverAlive() } ?? nil
            if stateToken != snapshot { guardSwitch(target, go); return } // the call moved on while we looked: judge again
            if CallLiveness.mustAsk(backed: true, serverAlive: alive) { switchPrompt = (target, { [weak self] in self?.leave(); go() }) }
            else {
                NSLog("CallManager: the call this phone was 'in' is over on the server: reset instead of asking")
                finish(nil); go()
            }
        }
    }

    /// Changes whenever the call state changes identity (a new attempt, a new room, back to idle): "is it still the same call?".
    private var stateToken: String {
        switch state {
        case .idle: return "idle"
        case let .ringing(c): return "ring:\(c.callId)"
        case let .securing(t, _, _): return "sec:\(t)\(attemptGen)"
        case let .inCall(room, _, id, _): return "in:\(id):\(ObjectIdentifier(room).hashValue)"
        }
    }

    /// Does anything real still back this state? Securing = its join attempt is running; in a call = the room is not over.
    private var isBacked: Bool {
        switch state {
        case .securing: return CallLiveness.backed(securing: true, attemptRunning: attemptRunning, roomEnded: false)
        case let .inCall(room, _, _, _): return CallLiveness.backed(securing: false, attemptRunning: true, roomEnded: room.phase == .ended)
        default: return false
        }
    }

    /// What the server says about the call we are in: true running, false over, nil cannot tell (voice channels, network trouble, just joined).
    private func serverAlive() async -> Bool? {
        guard case let .inCall(_, _, callId, source) = state else { return nil }
        switch source {
        case let .dm(conversationId):
            do {
                let r = try await core.conversationActiveCall(conversationId: conversationId) // nil = none running (a failure throws: unknown)
                return CallLiveness.dmAlive(activeCallId: r?.active == true ? r?.callId : nil, myCallId: callId)
            } catch { return nil }
        case let .huddle(_, huddleId, c):
            if c.isEmpty { return nil }
            // The core's list is a cache a missed `huddle:call_destroyed` leaves stale: look again before believing it.
            let refreshed = (try? await core.huddleRefresh(huddleId: huddleId)) != nil
            let listed = core.huddleCalls(huddleId: huddleId).contains { $0.callId == c }
            return CallLiveness.huddleAlive(refreshed: refreshed, listed: listed, connectedAgo: huddleConnectedAt.map { Date().timeIntervalSince($0) } ?? .infinity)
        case .voice: return nil
        }
    }

    /// The media never connected: take this account out of a server call again (not deliberate, so
    /// it never ends the call for everyone). Without this the server kept us in the roster as a
    /// ghost and every list showed "Return" for a call this phone was not in.
    private func leaveServerCallQuietly() {
        let c = core
        switch activeSource {
        case let .huddle(_, _, callId): if !callId.isEmpty { Task { try? await c.huddleLeave(callId: callId, deliberate: false) } }
        case let .voice(_, ch, _): Task { try? await c.voiceLeave(channelId: ch) }
        default: break   // a DM call: the other person may still be connected; the ring times out
        }
    }

    /// The id the core knows the current call by (call id / voice CHANNEL id), or nil when there is nothing to leave yet.
    private var activeCoreId: String? {
        switch activeSource {
        case let .huddle(_, _, callId): return callId.isEmpty ? nil : callId
        case let .voice(_, ch, _): return ch
        case .dm: return session?.callId
        case nil: return nil
        }
    }

    /// The person leaves (or a surface acts for them: the Leave button, CallKit's End, PiP). The request goes out only for a call THIS
    /// device is in right now (`CallEndPlan`; the core refuses a stale leave too), exactly once.
    func leave() {
        CallBeta.noteEnd("user")
        // Desktop SidebarConference.handleLeave: the leaver hears the leave cue too (the roster watcher dies with the room, so it cannot).
        if case .inCall = state { CallSounds.play(.leave) }
        let c = core
        let id = activeCoreId
        let plan = CallEndPlan.plan(.userLeave, inCall: id.map { c.callIn(id: $0) } ?? false)
        if plan.sendLeave, let id {
            switch activeSource {
            case .huddle: Task { try? await c.huddleLeave(callId: id, deliberate: true) }
            case .voice: Task { try? await c.voiceLeave(channelId: id) }
            default:
                var count = 1
                if case let .inCall(room, _, _, _) = state { count = room.tiles.count }
                Task { await c.callHangUp(callId: id, participantCount: UInt32(count)) }
            }
        }
        finish(nil, normalEnd: true)
    }

    /// LiveKit ended the room by itself (we did not leave). `DUPLICATE_IDENTITY` = another device of the account joined this call:
    /// close LOCALLY and quietly — no leave / end request (it would kick the device that took over), no rejoin offer (one tap from
    /// kicking it back), no error. Every other reason keeps the old behaviour: a lost connection with the rejoin banner.
    private var reconnectWatch: Task<Void, Never>?

    /// The room's end is the call's end (`roomEnded`); and a room that sits in "reconnecting" for `CallLiveness.reconnectGraceSeconds`
    /// has lost its connection for good even if LiveKit never says so (a phone that slept through the call): treated as dropped, so the
    /// state cannot stay "in a call" with nothing behind it.
    private func watchRoomPhase(_ room: CallRoom) {
        room.$phase.sink { [weak self, weak room] p in
            guard let self, let room, case let .inCall(r, _, _, _) = self.state, r === room else { return }
            switch p {
            case .ended: self.roomEnded(room)
            case .reconnecting:
                self.reconnectWatch?.cancel()
                self.reconnectWatch = Task { @MainActor [weak self, weak room] in
                    try? await Task.sleep(nanoseconds: UInt64(CallLiveness.reconnectGraceSeconds * 1_000_000_000))
                    guard !Task.isCancelled, let self, let room, case let .inCall(r, _, _, _) = self.state, r === room, room.phase == .reconnecting else { return }
                    NSLog("CallManager: room stuck reconnecting: treating the call as dropped")
                    CallRejoin.shared.dropped()
                    self.finish(nil, keepRejoin: true)
                }
            default: self.reconnectWatch?.cancel(); self.reconnectWatch = nil
            }
        }.store(in: &bag)
    }

    private func roomEnded(_ room: CallRoom) {
        let c = core
        let cause = CallEndPlan.cause(ofLiveKitReason: room.disconnectReason)
        let plan = CallEndPlan.plan(cause, inCall: true) // the UI is in this room: tear it down whatever the core's view
        if !plan.offerRejoin {
            NSLog("CallManager: taken over by another device (DUPLICATE_IDENTITY): closing locally, no leave")
            if let id = activeCoreId { c.callLeaveLocally(id: id) }
            CallBeta.noteEnd("remote") // desktop noteBetaDisconnect: DUPLICATE_IDENTITY counts as a remote end
            finish(plan.notice)
            return
        }
        CallRejoin.shared.dropped() // involuntary: keep the record, offer the banner
        finish(nil, keepRejoin: true)
    }

    // MARK: media controls (reported so everyone's roster shows them)

    private var wasMutedBeforeDeafen = false
    /// Desktop JoiningControlBar: mute / deafen pressed while the call is still "Securing…" — applied the moment it connects.
    @Published var joinMuted = false
    @Published var joinDeafened = false
    /// A 429 on a join / start: call buttons cool down until then (desktop callJoinFlow cooldownMs).
    private var cooldownUntil = Date.distantPast
    private func applyJoinIntent(_ room: CallRoom) {
        if joinDeafened { setDeafened(true) } else if joinMuted && room.micOn { setMic(false, cue: false) }
    }
    private func cooldownNotice() -> String? {
        let left = Int(cooldownUntil.timeIntervalSinceNow.rounded(.up))
        return left > 0 ? "Slow down — too many call attempts, try again in \(left)s." : nil
    }
    /// Desktop describeCallJoinFailure. The core hands over the server's own words, so the status is read from them.
    func joinFailureMessage(_ error: Error, kind: String) -> String? {
        CallBeta.joinFailed(stage: "rest", kind: kind)
        let raw = (error as? LocalizedError)?.errorDescription ?? "\(error)"
        let m = raw.lowercased()
        if m.contains("426") || m.contains("update required") { return raw }
        // call-key-ios: the core refused to start because the call's key could not be sent (it reached nobody else, or a verified
        // contact's safety number changed): its own words say why — "check your network" would send the person the wrong way.
        if kind == "dm-start", let c = error as? ClError, case let .Failed(msg) = c, msg.lowercased().contains("encryption key") || msg.lowercased().contains("safety number") { return msg }
        if m.contains("too many") || m.contains("429") || m.contains("throttl") || m.contains("slow down") {
            let secs = min(60, max(1, Int(m.range(of: #"\d+(?=\s*s)"#, options: .regularExpression).map { String(m[$0]) } ?? "") ?? 10))
            cooldownUntil = Date().addingTimeInterval(Double(secs))
            return "Slow down — too many call attempts, try again in \(secs)s."
        }
        if (m.contains("already") && m.contains("answered")) || m.contains("409") { return "This call was already joined from your other device." }
        if m.contains("start_calls") || (m.contains("missing_permission") && kind != "voice" && kind != "huddle-join") { return "Can't start a call — you don't have permission to start calls here. You can still join a call someone else has started." }
        if m.contains("403") || m.contains("permission") || m.contains("forbidden") { return kind == "voice" ? "You don't have permission to join this voice channel." : "You don't have permission to join this call." }
        if m.contains("404") || m.contains("410") || m.contains("not found") || m.contains("has ended") || m.contains("ended") { return "That call has ended." }
        switch kind {
        case "voice": return "Couldn't join the voice channel — check your network and try again."
        case "huddle-spawn", "dm-start": return "Couldn't start the call — check your network and try again."
        case "huddle-join": return "Couldn't join the call — check your network and try again."
        default: return "Cannot connect. The call might have ended."
        }
    }

    /// Desktop Dashboard hydrate: on coming back inside a call, ask whether it still runs; one that ended meanwhile is torn down with that toast.
    func checkStaleOnResume() {
        switch state { case .securing, .inCall: if !isBacked { finish(nil); return }; default: break }
        guard case let .inCall(_, _, callId, _) = state else { return }
        Task {
            let alive = await serverAlive()
            if alive == false, case let .inCall(_, _, id, _) = state, id == callId { finish("This call ended while your device was asleep.") }
        }
    }

    func setMic(_ on: Bool, cue: Bool = true) {
        guard case let .inCall(room, _, _, _) = state else { return }
        if on && serverMuted { return }
        if on && listenOnly { return }
        if on && deafened { if !serverDeafened { setDeafened(false) }; return }
        if cue { CallSounds.play(on ? .unmute : .mute) }
        micIntent = on; micIntentAt = Date()
        if let id = session?.callId { CallKitBridge.shared.appMuted(!on, callId: id) }
        Task { await room.setMic(on); report() }
    }
    /// ios-call-2 #3: the mic state last asked for (in-app or system), so the system's echo of an in-app toggle
    /// (CXSetMutedCallAction coming back through the provider) is recognised and does not cue twice.
    private var micIntent: Bool?
    private var micIntentAt: Date?

    /// The system call screen's Mute button (CallKit). In the call: the ordinary mic path, with our cue when the change started there.
    /// Still securing / connecting: the join intent, applied by `applyJoinIntent` once the room is up.
    func setMicFromSystem(muted: Bool) {
        guard case let .inCall(room, _, _, _) = state else { joinMuted = muted; return }
        // ios-call-2 #3: exactly ONE sound per mute change. The system call screen plays nothing of its own any more (mute mode
        // `.inputMixer`, CallRoom.connect), so a change that STARTS on the system screen gets our cue here; the echo of an
        // in-app toggle (same state as `micIntent`) stays silent.
        // An in-app toggle within the last 2 s is still in flight (room.setMic is async): judge against it, else the room.
        let recent = micIntentAt.map { Date().timeIntervalSince($0) < 2 } ?? false
        let current = recent ? (micIntent ?? room.micOn) : room.micOn
        setMic(!muted, cue: current == muted)
    }

    /// ios-call-pass: the system call screen's "Video" button (CallKit relaunches the app with a start-call activity): bring the
    /// call page up and turn the camera on when this account / channel may publish video (else just the page; its camera button
    /// explains why). Nothing happens without a call in progress.
    func systemVideoButton() {
        guard case let .inCall(room, _, _, source) = state else { return }
        minimized = false
        if !room.cameraOn && CallOverlay.videoAllowed(source, paid: paid) { setCamera(true) }
    }

    func setCamera(_ on: Bool) {
        guard case let .inCall(room, _, _, _) = state else { return }
        CallSounds.play(on ? .cameraOn : .cameraOff)
        Task { try? await room.setCamera(on); report() }
    }

    /// Deafen = hear nobody AND send nothing (desktop: a deafened mic is silenced).
    func setDeafened(_ on: Bool) {
        guard case let .inCall(room, _, _, _) = state else { return }
        if !on && serverDeafened { return }
        // Desktop toggleDeafen: remember whether the mic was already off; undeafen only restores it if it was not.
        if on && !deafened { wasMutedBeforeDeafen = !room.micOn }
        deafened = on
        CallSounds.play(on ? .deafen : .undeafen)
        Task {
            room.setDeafened(on)
            if on { await room.setMic(false) } else if !wasMutedBeforeDeafen && !serverMuted && !listenOnly && !CallAudio.pttEnabled { await room.setMic(true) }
            report()
        }
    }

    // MARK: screen share + rejoin (calls-os)

    func stopScreenShare() async {
        guard case let .inCall(room, _, _, _) = state else { return }
        await room.setScreenShare(false); report()
    }

    /// The descriptor of what this device is in right now (nil while keyless / idle).
    func rejoinSnapshot() -> CallRejoinFfi? {
        guard case let .inCall(_, title, callId, src) = state else { return nil }
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        switch src {
        case let .dm(conv):
            guard let k = core.callKey(conversationId: conv, callId: callId)?.keyB64 else { return nil }
            return CallRejoinFfi(kind: "dm", sessionId: callId, conversationId: conv, channelId: nil, title: title, callKeyB64: k, startedAtMs: now, lastSeenMs: now)
        case let .voice(_, ch, _): return CallRejoinFfi(kind: "voice", sessionId: callId, conversationId: nil, channelId: ch, title: title, callKeyB64: nil, startedAtMs: now, lastSeenMs: now)
        case let .huddle(_, hid, _): return CallRejoinFfi(kind: "huddle", sessionId: callId, conversationId: nil, channelId: hid, title: title, callKeyB64: nil, startedAtMs: now, lastSeenMs: now)
        }
    }

    /// "Rejoin" on the banner: a fresh join, with the persisted DM key put back in the key store first.
    func rejoin(_ d: CallRejoinFfi) {
        switch d.kind {
        case "dm":
            guard let conv = d.conversationId else { return }
            if let k = d.callKeyB64 { _ = core.rejoinAdoptKey(conversationId: conv, callId: d.sessionId, keyB64: k) }
            guardSwitch(d.title) { [self] in launch(title: d.title, video: false) { try await core.callJoin(conversationId: conv, callId: d.sessionId) } }
        case "voice": if let ch = d.channelId { joinVoice(serverId: nil, channelId: ch, name: d.title) }
        case "huddle": if let ch = d.channelId { joinHuddle(serverId: nil, huddleId: ch, callId: d.sessionId, title: d.title) }
        default: break
        }
    }

    /// ios-call-2: the room's share state changed by itself (broadcast started / stopped from the system).
    func reportMedia() { report() }

    private func report() {
        guard case let .inCall(room, _, _, src) = state else { return }
        switch src {
        case let .huddle(_, _, callId): core.callReportMedia(channelId: nil, callId: callId, camera: room.cameraOn, screenShare: room.screenOn, muted: !room.micOn, deafened: deafened)
        case let .voice(_, ch, _): core.callReportMedia(channelId: ch, callId: nil, camera: room.cameraOn, screenShare: room.screenOn, muted: !room.micOn, deafened: deafened)
        case .dm: break
        }
    }

    private func launchServer(title: String, pending: Source, rest: @escaping () async throws -> ServerSession) {
        switch state { case .inCall, .securing: return; default: break }
        if let n = cooldownNotice() { notice = n; return }
        let failKind: String = { switch pending { case .voice: return "voice"; case let .huddle(_, _, c): return c.isEmpty ? "huddle-spawn" : "huddle-join"; default: return "dm-join" } }()
        state = .securing(title: title, stalled: false, source: pending)
        minimized = false
        refreshPaid()
        startAttempt { [self] in
            guard await Self.micAllowed() else { notice = "Cipherline needs the microphone for calls."; state = .idle; return }
            let s: ServerSession
            do { s = try await Self.withTimeout(Self.restJoinSeconds) { if Self.devFault == "rest" { try await Task.sleep(nanoseconds: 60_000_000_000) }; return try await rest() } } catch {
                #if DEBUG
                NSLog("callkit: REST join/start failed: \(error)")
                #endif
                if Task.isCancelled { return } // cancelled (Cancel / leave): a newer attempt may own the state now
                let msg = joinFailureMessage(error, kind: failKind) ?? "Couldn't join the call — check your network and try again."
                state = .idle
                let retry: (() -> Void)? = cooldownNotice() == nil ? { [weak self] in self?.launchServer(title: title, pending: pending, rest: rest) } : nil
                joinFailure = JoinFailure(message: msg, waitingForKey: false, retry: retry)
                return
            }
            await enterServerRoom(s)
        }
    }

    private func enterServerRoom(_ s: ServerSession) async {
        state = .securing(title: s.title, stalled: false, source: s.source)
        // Fail closed: wait for the channel-derived key; `stalled` only changes the words.
        let since = Int64(Date().timeIntervalSince1970 * 1000)
        var key: CallKeyFfi?
        let waitStart = Date()
        var noticed = false
        while key == nil {
            if Task.isCancelled { return }
            let gate = core.voiceKeyGate(channelId: s.keyChannel, waitingSinceMs: since)
            if gate.connect && Self.devFault != "key" { key = gate.key } else {
                state = .securing(title: s.title, stalled: gate.stalled, source: s.source)
                let waited = Date().timeIntervalSince(waitStart)
                if waited > Self.keyGiveUpSeconds {
                    CallBeta.joinFailed(stage: "key_timeout", kind: "server", reason: "timeout")
                    leaveServerCallQuietly(); finish(nil)
                    // The 20 s "still securing" alert may be up: an alert whose binding stays true keeps its old words, so close it
                    // first and show the give-up one a moment later (seen on the simulator: the 60 s text never replaced it).
                    let giveUp = JoinFailure(message: Self.keyTimeoutMessage, waitingForKey: false, retry: { [weak self] in self?.retryServer(s) })
                    joinFailure = giveUp
                    return
                }
                if waited > Self.keyNoticeSeconds && !noticed {
                    noticed = true
                    CallBeta.joinFailed(stage: "key_wait", kind: "server", reason: "timeout")
                    joinFailure = JoinFailure(message: "This call can't be secured yet — its encryption key hasn't reached this phone. It only connects once it's end-to-end encrypted.", waitingForKey: true, retry: { [weak self] in self?.leaveServerCallQuietly(); self?.finish(nil); self?.retryServer(s) })
                }
                try? await Task.sleep(nanoseconds: 500_000_000)
            }
        }
        if noticed, joinFailure?.waitingForKey == true { joinFailure = nil }
        guard let key, let raw = Data(base64Encoded: key.keyB64) else { finish("Couldn’t secure the call."); return }
        let room = CallRoom()
        room.setKey(raw, ringIndex: Int32(key.ringIndex))
        deafened = false; serverMuted = false; serverDeafened = false
        // Listen-only: the channel denies SPEAK or the token carries no mic grant (desktop
        // publishGrants): join without publishing the mic, or LiveKit fails the whole join.
        var serverId: String?
        switch s.source { case let .huddle(sid, _, _): serverId = sid; case let .voice(sid, _, _): serverId = sid; default: break }
        let canSpeak = serverId.flatMap { core.callsChannelInfo(serverId: $0, channelId: s.keyChannel)?.canSpeak } ?? true
        listenOnly = !canSpeak || !LiveKitGrant.micAllowed(s.token)
        state = .inCall(room: room, title: s.title, callId: s.roomId, source: s.source)
        huddleConnectedAt = Date()
        inCallSince = Date()
        watchRoomPhase(room)
        trackAwake(room)
        let url = Self.devFault == "connect" ? "ws://10.255.255.1:7880" : s.url
        do { try await Self.withTimeout(Self.connectSeconds) { try await room.connect(url: url, token: s.token, video: false, publishMic: !self.listenOnly) } }
        catch {
            NSLog("CallManager: connect failed: \(error)")
            CallBeta.joinFailed(stage: "connect", kind: "server", reason: error is JoinTimeout ? "timeout" : "media_connect")
            leaveServerCallQuietly(); finish(nil)
            joinFailure = JoinFailure(message: Self.connectTimeoutMessage, waitingForKey: false, retry: { [weak self] in self?.retryServer(s) })
            return
        }
        applyJoinIntent(room)
        if let me = core.userId() { room.setOwnAvatar(core.avatarId(userId: me)) }
        report()
        // Voice channels and huddles hear the same join / leave cues as DM calls (desktop CallPane serves every call kind). This path
        // never started the watcher, so server calls were silent on iOS; Android's enterServerRoom has always started CallCues.
        cues = CallSounds.watch(room, outgoing: false)
        room.entranceTransport = EntranceTransport.start(room)
        _ = AnnotationTransport.start(room, canRequest: annotCanRequest(s)) // lane annotation
        CallRejoin.shared.begin()
        // Rotation on a live call: a newer channel epoch = a new room key, swapped without reconnecting.
        var epoch = key.epoch
        while !Task.isCancelled {
            try? await Task.sleep(nanoseconds: 2_000_000_000)
            guard case let .inCall(r, _, _, _) = state, r === room else { return }
            let g = core.voiceKeyGate(channelId: s.keyChannel, waitingSinceMs: nil)
            if g.connect, let k = g.key, k.epoch != epoch, let raw = Data(base64Encoded: k.keyB64) { room.setKey(raw, ringIndex: Int32(k.ringIndex)); epoch = k.epoch }
        }
    }

    /// Retry from a failed server join: the same session, from the top (a fresh REST join through the source).
    private func retryServer(_ s: ServerSession) {
        joinFailure = nil
        switch state { case .inCall, .securing: return; default: break }
        state = .securing(title: s.title, stalled: false, source: s.source)
        startAttempt { [self] in await enterServerRoom(s) }
    }

    private func onForceMove(_ mv: ForceMoveFfi) {
        var prevServer: String?
        switch activeSource {
        case let .huddle(sid, _, _): prevServer = sid
        case let .voice(sid, _, _): prevServer = sid
        default: return
        }
        let dest = Source.huddle(serverId: mv.serverId ?? prevServer, huddleId: mv.huddleId, callId: mv.callId)
        let old: CallRoom? = { if case let .inCall(r, _, _, _) = state { return r }; return nil }()
        state = .securing(title: mv.callName.isEmpty ? "Call" : mv.callName, stalled: false, source: dest)
        // Leave the source room ourselves, WITHOUT a leave request (the server already moved us).
        if let old { Task { await old.leave() } }
        task?.cancel()
        if let n = mv.notice { notice = n }
        CallSounds.play(.callMoved)
        let s = ServerSession(source: dest, roomId: mv.callId, title: mv.callName.isEmpty ? "Call" : mv.callName, url: mv.livekitUrl, token: mv.livekitToken, keyChannel: mv.huddleId)
        startAttempt { [self] in await enterServerRoom(s) }
    }

    private func launch(title: String, video: Bool, rest: @escaping () async throws -> CallSessionFfi) {
        switch state { case .inCall, .securing: return; default: break }
        if let n = cooldownNotice() { notice = n; return }
        state = .securing(title: title, stalled: false, source: nil)
        minimized = false
        refreshPaid()
        // DM / group calls belong to CallKit: LiveKit must not touch the audio session before CallKit activates it.
        CallKitBridge.prepareAudio(callKitManaged: CallKitBridge.enabled)
        startAttempt { [self] in
            guard await Self.micAllowed() else {
                notice = "Cipherline needs the microphone for calls."; state = .idle
                if let a = answeringCallId { CallKitBridge.shared.answerFailed(callId: a); answeringCallId = nil }
                return
            }
            let s: CallSessionFfi
            do { s = try await Self.withTimeout(Self.restJoinSeconds) { try await rest() } } catch {
                if Task.isCancelled { return } // cancelled (Cancel / leave): a newer attempt may own the state now
                if let n = joinFailureMessage(error, kind: startedByMe ? "dm-start" : "dm-join") { joinFailure = JoinFailure(message: n, waitingForKey: false, retry: nil) }
                if let a = answeringCallId { CallKitBridge.shared.answerFailed(callId: a); answeringCallId = nil }
                state = .idle; return
            }
            session = s
            #if DEBUG
            NSLog("callkit: REST ok; waiting for the call key / connecting")
            #endif
            CallKitBridge.shared.sessionStarted(callId: s.callId, conversationId: s.conversationId, title: title, video: video, answeringIncoming: answeringCallId == s.callId.lowercased() || answeringCallId == s.callId)
            answeringCallId = nil
            let src = Source.dm(conversationId: s.conversationId)
            // Fail closed: `stalled` only changes the words, it never connects without a key.
            let since = Int64(Date().timeIntervalSince1970 * 1000)
            var key = s.key
            let waitStart = Date()
            while key == nil {
                if Task.isCancelled { return }
                if Date().timeIntervalSince(waitStart) > Self.keyGiveUpSeconds {
                    CallBeta.joinFailed(stage: "key_timeout", kind: "dm", reason: "timeout")
                    finish(nil); joinFailure = JoinFailure(message: Self.keyTimeoutMessage, waitingForKey: false, retry: nil); return
                }
                let gate = core.callKeyGate(conversationId: s.conversationId, callId: s.callId, waitingSinceMs: since)
                if gate.connect { key = gate.key } else {
                    state = .securing(title: title, stalled: gate.stalled, source: src)
                    try? await Task.sleep(nanoseconds: 500_000_000)
                }
            }
            guard let key, let raw = Data(base64Encoded: key.keyB64) else { finish("Couldn’t secure the call."); return }
            let room = CallRoom()
            room.setKey(raw, ringIndex: Int32(key.ringIndex))
            deafened = false
            listenOnly = !LiveKitGrant.micAllowed(s.livekitToken)
            state = .inCall(room: room, title: title, callId: s.callId, source: src)
            inCallSince = Date()
            room.$tiles.sink { [weak self, weak room] _ in
                guard let self, let room, let id = self.session?.callId else { return }
                self.core.callRoomState(callId: id, connected: room.phase == .connected, participantUserIds: room.participantUserIds())
            }.store(in: &bag)
            watchRoomPhase(room)
            #if DEBUG
            NSLog("callkit: key ok; connecting LiveKit")
            #endif
            trackAwake(room)
            do { try await Self.withTimeout(Self.connectSeconds) { try await room.connect(url: s.livekitUrl, token: s.livekitToken, video: video, publishMic: !self.listenOnly) } }
            catch {
                // Ended while connecting (the person left, the system or the other side ended it, a newer attempt took over): `finish` already
                // tore everything down (it cancels this task and clears `session`). Not a connection failure, so no "Couldn't join the call"
                // over a call that was ended on purpose. A real failure (a LiveKit timeout) leaves both intact and takes the path below.
                if Task.isCancelled || session?.callId != s.callId { NSLog("CallManager: call ended while connecting"); return }
                NSLog("CallManager: connect failed: \(error)")
                CallBeta.joinFailed(stage: "connect", kind: "dm", reason: error is JoinTimeout ? "timeout" : "media_connect")
                leaveServerCallQuietly(); finish(nil); joinFailure = JoinFailure(message: Self.connectTimeoutMessage, waitingForKey: false, retry: nil); return
            }
            applyJoinIntent(room)
            CallKitBridge.shared.mediaConnected(callId: s.callId)
            if let me = core.userId() { room.setOwnAvatar(core.avatarId(userId: me)) }
            cues = CallSounds.watch(room, outgoing: startedByMe)
            room.entranceTransport = EntranceTransport.start(room)
            _ = AnnotationTransport.start(room, canRequest: true) // lane annotation: DM / group calls may always ask
            CallRejoin.shared.begin()
            // Media that never decrypts: tell the core (it re-requests the key; rate-limited).
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 5_000_000_000)
                let remotes = room.tiles.filter { !$0.isLocal }
                if !remotes.isEmpty, !remotes.contains(where: \.encrypted) { core.callDecryptFailed(callId: s.callId) }
            }
        }
    }

    // MARK: calls-3 (#4) — a call ended for everyone (uncompiled twin of Android CallManager.checkHuddleEnded / endedForEveryone)
    private var huddleConnectedAt: Date?
    /// When this phone's call page opened (nil = not in a call): the length the rate-the-app rule reads (ReviewPrompt.swift).
    private var inCallSince: Date?
    private var endCheckRunning = false
    private func checkHuddleEnded(_ channelId: String?) {
        guard case .inCall = state, case let .huddle(_, huddleId, callId) = activeSource, !callId.isEmpty else { return }
        if let ch = channelId, ch != huddleId { return }
        guard let at = huddleConnectedAt, Date().timeIntervalSince(at) > 4, !endCheckRunning else { return }
        endCheckRunning = true
        Task { @MainActor in
            defer { endCheckRunning = false }
            if core.huddleCalls(huddleId: huddleId).contains(where: { $0.callId == callId }) { return }
            guard (try? await core.huddleRefresh(huddleId: huddleId)) != nil else { return }
            if !core.huddleCalls(huddleId: huddleId).contains(where: { $0.callId == callId }) { endedForEveryone(callId) }
        }
    }

    /// The call was ended for everyone (by us from the call card, or by someone else): leave it, no leave request.
    func endedForEveryone(_ callId: String, byMe: Bool = false) {
        guard case let .huddle(_, _, c) = activeSource, c == callId else { return }
        NSLog("CallManager: call ended for everyone — leaving (byMe=\(byMe))")
        CallBeta.noteEnd("remote")
        CallSounds.play(.callEnded)
        finish(byMe ? nil : "Call ended: This call no longer exists.", normalEnd: true)
    }

    /// calls-3: an in-call message (camera failures…).
    func announce(_ msg: String) { notice = msg }

    private func finish(_ message: String?, keepRejoin: Bool = false, normalEnd: Bool = false) {
        huddleConnectedAt = nil
        // Rate-the-app: only a call that was really up and ended the normal way is a "good moment"; the core decides if it was long enough.
        var wasInCall = false
        if case .inCall = state { wasInCall = true }
        let callSecs = wasInCall ? ReviewPromptPlan.callSeconds(connectedAt: inCallSince, now: Date()) : nil
        inCallSince = nil
        if keepRejoin { CallBeta.noteEnd("dropped") }
        UIApplication.shared.isIdleTimerDisabled = false // keep-awake ends with the call
        awakeBag.removeAll()
        UIDevice.current.isProximityMonitoringEnabled = false
        lastHasVideo = nil
        if let s = session { CallKitBridge.shared.callFinished(callId: s.callId) }
        if !keepRejoin { CallRejoin.shared.end() }
        if case let .inCall(room, _, _, _) = state { Task { await room.leave() } }
        if let s = session { core.callRoomState(callId: s.callId, connected: false, participantUserIds: []) }
        session = nil
        cues?.cancel(); cues = nil
        task?.cancel(); task = nil; attemptRunning = false
        reconnectWatch?.cancel(); reconnectWatch = nil
        if let message { notice = message }
        minimized = false
        deafened = false
        joinMuted = false; joinDeafened = false
        listenOnly = false
        CallPip.shared.detach()
        pipTimer?.invalidate(); pipTimer = nil; pipShown = nil
        state = .idle
        if normalEnd, !keepRejoin, let callSecs { ReviewPrompt.afterCall(secs: callSecs) }
    }

    private static func micAllowed() async -> Bool {
        await withCheckedContinuation { c in AVAudioSession.sharedInstance().requestRecordPermission { c.resume(returning: $0) } }
    }
}

/// Drawn over the whole app: incoming ring, "Securing call…", and the call page.
struct CallOverlay: View {
    @ObservedObject var calls = CallManager.shared
    @ObservedObject var callKit = CallKitBridge.shared

    var body: some View {
        ZStack {
        switch calls.state {
        case .idle: EmptyView()
        case let .ringing(call) where CallKitBridge.enabled && callKit.isShown(call.callId):
            EmptyView() // the system call UI is the ring
        case let .ringing(call):
            let name = call.callerName ?? "Someone"
            VStack(spacing: 0) {
                Spacer()
                // ios-calls-3 #6: the caller's real profile picture (a still frame for an animated one, no decoration ring), initials only
                // when they have none. The system (CallKit) screen cannot show it — see docs/handoff/ios-calls-3.md.
                ClAvatar(id: call.callerUserId, name: name, size: 112)
                    .environment(\.avatarAnimates, false).environment(\.avatarDecorations, false)
                    .task(id: call.callerUserId) { _ = await Avatars.shared.load(call.callerUserId) }
                ClText(name, Cl.Roles.title).padding(.top, 20)
                ClText(call.isGroup ? "Incoming group call" : "Incoming call", Cl.Roles.caption, tone: .secondary)
                if !call.isGroup { CallerTrustBadge(callerUserId: call.callerUserId, name: name) }
                // Desktop's incoming-call card: 64 pt round buttons with "Decline" / "Answer" under them
                // (VoiceOver "Decline call" / "Answer call"); labels wrap, never clip, at large sizes.
                HStack(alignment: .top, spacing: 48) {
                    RingButton(icon: .phoneHangUp, label: "Decline", description: "Decline call", bg: ClDark.Colors.flash, glyph: .white) { calls.decline(call) }
                    RingButton(icon: .phoneCall, label: "Answer", description: "Answer call", bg: ClDark.OkButton.cap, glyph: ClDark.OkButton.on) { calls.accept(call) }
                }
                .padding(.top, 48)
                Spacer()
            }
            .padding(.horizontal, 24) // ios-call-pass: Android's 24 dp page margin (the trust note ran edge to edge)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(ClDark.Colors.abyss.ignoresSafeArea())
            .transition(.scale(scale: 0.94).combined(with: .opacity))
        case let .securing(title, stalled, _):
            VStack(spacing: 8) {
                ClText(title, Cl.Roles.title, align: .center)
                // Desktop CallKeyGate copy: waiting never becomes an unencrypted call.
                ClText(stalled ? "Securing the call is taking longer than usual. It will only connect once it’s end-to-end encrypted." : "Securing call…",
                       Cl.Roles.body, tone: .secondary, align: .center)
                // Desktop JoiningControlBar: mute / deafen / leave while it is still connecting; applied on connect.
                HStack(spacing: 12) {
                    ConsoleButton(icon: calls.joinMuted || calls.joinDeafened ? .micOff : .mic, label: calls.joinMuted || calls.joinDeafened ? "Join muted: on" : "Join muted: off", tone: calls.joinMuted || calls.joinDeafened ? .off : .neutral, size: 52) {
                        if calls.joinDeafened { calls.joinDeafened = false; calls.joinMuted = false } else { calls.joinMuted.toggle() }
                    }
                    ConsoleButton(icon: calls.joinDeafened ? .headphonesOff : .headphones, label: calls.joinDeafened ? "Join deafened: on" : "Join deafened: off", tone: calls.joinDeafened ? .off : .neutral, size: 52) {
                        calls.joinDeafened.toggle(); calls.joinMuted = calls.joinDeafened
                    }
                    ConsoleButton(icon: .phoneHangUp, label: "Leave Call", tone: .danger, size: 52) { calls.leave() }
                }.padding(.top, 24)
            }
            .padding(24)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(ClDark.Colors.abyss.ignoresSafeArea())
            .transition(.opacity)
        case let .inCall(room, title, _, source):
            if calls.minimized {
                // The call page folds down into the bar and rises back out of it.
                InCallBar(room: room, title: title, isDm: { if case .dm = source { return true }; return false }()) { calls.minimized = false }
                    .background(CallPipAnchor()) // ios-call-2 #6: a minimised call keeps its PiP source view
                    .transition(.move(edge: .top).combined(with: .opacity))
            } else {
                CallView(call: room, title: title, canPublishVideo: canVideo(source, paid: calls.paid),
                         cameraNoPerm: calls.paid && !canVideo(source, paid: calls.paid), shareNoPerm: calls.paid && !canShare(source, paid: calls.paid),
                         canShare: canShare(source, paid: calls.paid), showDeafen: true,
                         onMinimize: { calls.minimized = true }, source: source) { calls.leave() }
                    .transition(.move(edge: .bottom))
                    .zIndex(1)
            }
        }
        // call-popups-dark: the call's own dark dialog (ClDialog, island-aware), not a system alert — an alert takes the WINDOW's
        // appearance, so under a light theme it was a pale card over the dark call.
        if let sw = calls.switchPrompt {
            ClDialog(title: "Leave Current Call?", message: "You're already in a call. Leave it and join \(sw.0)?",
                     primary: ("Leave & Join", { let go = calls.switchPrompt?.1; calls.switchPrompt = nil; go?() }),
                     secondary: ("Cancel", { calls.switchPrompt = nil }))
                .transition(.opacity)
        }
        // Desktop toasts (moved, disconnected, couldn't join…).
        if let n = calls.notice {
            VStack {
                ClText(n, Cl.Roles.caption, align: .center).padding(10)
                    .background(ClDark.Colors.raise, in: RoundedRectangle(cornerRadius: 10))
                    .padding(.top, 54).padding(.horizontal, 24)
                Spacer()
            }
            .allowsHitTesting(false)
            .task(id: n) { try? await Task.sleep(nanoseconds: 3_500_000_000); if calls.notice == n { calls.notice = nil } }
            .transition(.move(edge: .top).combined(with: .opacity))
        }
        // call-popups-dark: a SERVER page's sheet (a call pill on the servers page), drawn here for its z-order: it follows the theme.
        CallsChannelSheetHost().clLeaveIsland()
        // calls-ux-2 (B4): a stuck or failed join always says why and can be retried or cancelled.
        // The app's dark dialog (Android: deep + 1 pt border + radius 14), not the pale system alert. Its words always
        // follow `joinFailure`, so the 60 s give-up replaces the 20 s notice in place.
        if let f = calls.joinFailure {
            ClDialog(title: f.waitingForKey ? "Still securing the call" : "Couldn’t join the call", message: f.message,
                     primary: f.retry.map { r in ("Retry", { calls.dismissJoinFailure(); r() }) },
                     secondary: (f.waitingForKey ? "Cancel" : (f.retry == nil ? "OK" : "Cancel"), { calls.dismissJoinFailure(); if f.waitingForKey { calls.leave() } }))
                .transition(.opacity)
        }
        if calls.soloKicked {
            ClDialog(title: "Call ended", message: "You were removed from the call because you were alone for 15 minutes.",
                     secondary: ("Got it", { calls.soloKicked = false }))
                .transition(.opacity)
        }
        }
        .animation(.cl(Cl.Easings.glide, Cl.Timings.drift), value: stage)
        .animation(.cl(Cl.Easings.decelerate, Cl.Timings.toastIn), value: calls.notice)
        // ios-accessibility: while the call screen (our ring, "Securing call…", the full call page) covers the app, VoiceOver stays
        // on it and never reaches the app behind (Android's remaining #2; the call is an overlay here, not a presented screen).
        // A modal trait, not `.accessibilityHidden(false/true)` on the app: an outer hidden(false) re-exposed covered pages.
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(coversApp ? .isModal : [])
        .clIsland()   // app themes: the call stage stays Dark in every theme (spec §4)
    }

    private var coversApp: Bool {
        switch calls.state {
        case .idle: return false
        case let .ringing(c): return !(CallKitBridge.enabled && callKit.isShown(c.callId))
        case .securing: return true
        case .inCall: return !calls.minimized
        }
    }

    /// Which page the overlay shows (drives its transitions).
    private var stage: Int {
        switch calls.state {
        case .idle: 0
        case .ringing: 1
        case .securing: 2
        case .inCall: calls.minimized ? 4 : 3
        }
    }

    /// Free tier is audio-only (desktop canPublishVideo; the token enforces it), and server calls
    /// also need the channel's VIDEO bit.
    private func canShare(_ src: CallManager.Source, paid: Bool) -> Bool {
        let e = Core.shared.engine
        switch src {
        case let .huddle(sid, hid, _): return sid.flatMap { e.callsChannelInfo(serverId: $0, channelId: hid)?.canScreenShare } ?? paid
        case let .voice(sid, ch, _): return sid.flatMap { e.callsChannelInfo(serverId: $0, channelId: ch)?.canScreenShare } ?? paid
        case .dm: return paid
        }
    }

    private func canVideo(_ src: CallManager.Source, paid: Bool) -> Bool { Self.videoAllowed(src, paid: paid) }

    static func videoAllowed(_ src: CallManager.Source, paid: Bool) -> Bool {
        let e = Core.shared.engine
        switch src {
        case let .huddle(sid, hid, _): return sid.flatMap { e.callsChannelInfo(serverId: $0, channelId: hid)?.canVideo } ?? paid
        case let .voice(sid, ch, _): return sid.flatMap { e.callsChannelInfo(serverId: $0, channelId: ch)?.canVideo } ?? paid
        case .dm: return paid
        }
    }
}

/// The minimised call — desktop's FloatingHuddleCard look (the merged lume-rimmed call card that
/// follows you around the app) as a slim card under the status bar: channel icon on a lume tile,
/// the call name, a padlock + "N in call · M:SS", who is talking, then Mute and Leave as console
/// buttons. A tap anywhere else opens the call page. Mirrors Android `CallOverlay.InCallBar`.
private struct InCallBar: View {
    @ObservedObject var room: CallRoom
    let title: String
    var isDm = false
    let onOpen: () -> Void
    @ObservedObject private var calls = CallManager.shared
    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)
        let talking = Array(room.tiles.filter(\.speaking).prefix(3))
        VStack {
            HStack(spacing: 10) {
                ClIconView(icon: isDm ? .phoneCall : .volume, size: 18, color: ClDark.Colors.lume)
                    .frame(width: 36, height: 36)
                    .background(ClDark.Colors.lume.opacity(0.15), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                VStack(alignment: .leading, spacing: 1) {
                    ClText(title, Cl.Roles.rowTitle, color: ClDark.Colors.lume, lines: 1)
                    HStack(spacing: 4) {
                        ClIconView(icon: .lock, size: 10, color: ClDark.Colors.faint)
                        // ios-call-pass: on a 375 pt phone "2 in call · 1…" lost the timer; the short form keeps it.
                        ViewThatFits(in: .horizontal) {
                            if let at = room.connectedAtMs {
                                CallTimerText(sinceMs: at, prefix: "\(room.tiles.count) in call · ", role: Cl.Roles.mono).fixedSize()
                                CallTimerText(sinceMs: at, prefix: "\(room.tiles.count) · ", role: Cl.Roles.mono).fixedSize()
                            } else {
                                ClText("\(room.tiles.count) in call", Cl.Roles.mono, color: ClDark.Colors.faint, lines: 1).fixedSize()
                                ClText("\(room.tiles.count)", Cl.Roles.mono, color: ClDark.Colors.faint, lines: 1).fixedSize()
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if !talking.isEmpty {
                    HStack(spacing: -6) { ForEach(talking) { t in SpeakingAvatar(userId: t.id, name: t.name, size: 24, speaking: true, glow: 3) } }
                }
                if !calls.listenOnly {
                    ConsoleButton(icon: room.micOn ? .mic : .micOff, label: room.micOn ? "Mute" : "Unmute", tone: room.micOn ? .neutral : .off, size: 48) {
                        if calls.serverMuted && !room.micOn { calls.notice = "You've been server muted — you can't override this" } else { calls.setMic(!room.micOn) }
                    }
                }
                // Server calls: Deafen too (desktop FloatingHuddleCard carries mute + deafen).
                do {
                    ConsoleButton(icon: calls.deafened ? .headphonesOff : .headphones, label: calls.deafened ? "Undeafen" : "Deafen", tone: calls.deafened ? .off : .neutral, size: 48) {
                        if calls.serverDeafened { calls.notice = "You've been server deafened — you can't override this" } else { calls.setDeafened(!calls.deafened) }
                    }
                }
                ConsoleButton(icon: .phoneHangUp, label: "Leave Call", tone: .danger, size: 48) { calls.leave() }
            }
            .padding(.leading, 8).padding(.trailing, 6).padding(.vertical, 6)
            .background(ZStack { shape.fill(ClDark.Colors.deep); shape.fill(ClDark.Colors.lume.opacity(0.06)) })
            .overlay(shape.strokeBorder(ClDark.Colors.lume.opacity(0.35), lineWidth: 1))
            .contentShape(shape)
            .onTapGesture(perform: onOpen)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("\(title), \(room.tiles.count) in call. Open call")
            .frame(maxWidth: 560)
            .padding(.horizontal, 10).padding(.top, 4)
            Spacer()
        }
    }
}

/// The LiveKit token's publish grant (desktop `publishGrants`): read-only, the server signed it.
enum LiveKitGrant {
    /// False only when the token says the mic may not be published. Unreadable = true (the server
    /// still enforces it; we only avoid a doomed publish).
    static func micAllowed(_ token: String) -> Bool {
        let parts = token.split(separator: ".")
        guard parts.count > 1 else { return true }
        var b64 = String(parts[1]).replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        while b64.count % 4 != 0 { b64 += "=" }
        guard let data = Data(base64Encoded: b64),
              let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let v = json["video"] as? [String: Any] else { return true }
        if let cp = v["canPublish"] as? Bool, !cp { return false }
        // Absent or empty = every source (LiveKit grant semantics).
        guard let src = v["canPublishSources"] as? [String], !src.isEmpty else { return true }
        return src.contains { $0.caseInsensitiveCompare("microphone") == .orderedSame }
    }
}


/// One incoming-call action: a 64 pt round button with its label under it, read as one button.
private struct RingButton: View {
    let icon: ClIcon; let label: String; let description: String; let bg: Color; let glyph: Color
    let action: () -> Void
    var body: some View {
        Button(action: action) {
            VStack(spacing: 8) {
                ZStack { Circle().fill(bg); ClIconView(icon: icon, size: 26, color: glyph) }.frame(width: 64, height: 64)
                ClText(label, Cl.Roles.caption, tone: .secondary, align: .center)
            }
            .frame(minWidth: 88, maxWidth: 120)
            .padding(.vertical, 6)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(description)
        .accessibilityAddTraits(.isButton)
    }
}
