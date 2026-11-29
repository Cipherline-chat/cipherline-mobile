import Foundation
import LiveKit

// Twin of Android calls/annotation/AnnotationTransport.kt (desktop hooks/useAnnotationTransport.ts). In-call annotation bound to
// one LiveKit room; every decision is the Rust core's (cl_sync::annotation via AnnotationSessionFfi). Wire-compatible with
// desktop on data topic "annot", reliable. iOS: WRITTEN BLIND (the Mac build host was unreachable) — not compiled.
//
// Confidentiality: data-channel E2EE needs RoomOptions(encryptionOptions:) on LiveKit Swift 2.18.0 — the deprecated
// e2eeOptions encrypts media only (E2EEManager.isDataChannelEncryptionEnabled = enabled && options != nil). CallRoom now builds
// the room with encryptionOptions (see the lane note there).

@MainActor
final class AnnotationTransport: ObservableObject {
    static var current: AnnotationTransport? { didSet { NotificationCenter.default.post(name: .annotationTransportChanged, object: nil) } }

    let call: CallRoom
    let session: AnnotationSessionFfi
    /// Bumps whenever something a renderer or control shows has changed.
    @Published private(set) var version: UInt64 = 0
    /// The track key in the fullscreen viewer (the only drawing surface on a phone).
    @Published var surfaceTrack: String?
    /// True while a finger is down drawing a stroke: the colour bar gets out of the way.
    @Published var penDown = false
    private var queue: [AnnotOutboundFfi] = []
    private var sending = false
    private var flushTask: Task<Void, Never>?
    private var flushAt: Int64?
    private var tick: Task<Void, Never>?
    private var lastAttrs: [String: String] = [:]

    nonisolated static let sourceCamera = "camera"
    nonisolated static let sourceShare = "screen_share"
    nonisolated static let attrCaptured = "cl.annot_cap"
    nonisolated static let attrOverlay = "cl.annot_ovl"

    private init(_ call: CallRoom, canRequest: Bool) {
        self.call = call
        session = AnnotationSessionFfi(me: call.localIdentity ?? "", room: call.room.name ?? "", salt: UInt64.random(in: 0 ... UInt64.max))
        session.setCanRequest(can: canRequest)
    }

    static func start(_ call: CallRoom, canRequest: Bool) -> AnnotationTransport {
        current?.stop()
        let t = AnnotationTransport(call, canRequest: canRequest)
        current = t
        call.annotationTransport = t
        t.tick = Task { @MainActor [weak t] in
            while let t, !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                t.session.setIdentity(me: t.me(), room: t.call.room.name ?? "")
                _ = t.session.tick(nowMs: t.now())
                t.syncSurfaces()
            }
        }
        t.syncSurfaces()
        return t
    }

    func me() -> String { call.localIdentity ?? "" }
    private func now() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    func pump() {
        queue.append(contentsOf: session.takeOutbox())
        if !sending { sendNext() }
        if let due = session.flushDue(), due != flushAt {
            flushAt = due
            flushTask?.cancel()
            flushTask = Task { @MainActor [weak self] in
                guard let self else { return }
                try? await Task.sleep(nanoseconds: UInt64(max(0, due - self.now())) * 1_000_000)
                self.flushAt = nil
                self.session.flush(nowMs: self.now()); self.pump()
            }
        }
        version = session.version()
    }

    /// One sender, in order (a stroke.append must never overtake its stroke.begin).
    private func sendNext() {
        guard !queue.isEmpty else { sending = false; return }
        sending = true
        let o = queue.removeFirst()
        Task { @MainActor in
            _ = await call.publishData(o.bytes, topic: annotTopic(), to: o.to)
            self.sendNext()
        }
    }

    /// From CallRoom's didReceiveData (topic "annot").
    func onData(sender: String?, payload: Data) {
        session.setIdentity(me: me(), room: call.room.name ?? "")
        let r = session.onData(sender: sender, payload: payload, nowMs: now())
        if r.queuedRequest { CallSounds.play(.annotationRequest) }
        pump()
    }

    func participantLeft(_ identity: String) { session.participantLeft(identity: identity, nowMs: now()); pump() }

    /// Our live surfaces and the remote ones we receive, from the room.
    func syncSurfaces() {
        let id = me()
        var owned: [String] = []
        var sharing = false
        if !id.isEmpty {
            for pub in call.room.localParticipant.trackPublications.values {
                if pub.source == .camera && !pub.isMuted { owned.append(annotTrackKey(identity: id, source: Self.sourceCamera)) }
                if pub.source == .screenShareVideo { owned.append(annotTrackKey(identity: id, source: Self.sourceShare)); sharing = true }
            }
        }
        session.syncOwnedSurfaces(keys: owned, nowMs: now())
        var remote: [String] = []
        for p in call.room.remoteParticipants.values {
            guard let pid = p.identity?.stringValue, !ShareAudioHelper.isHelper(pid) else { continue } // share-audio: not a person
            for pub in p.trackPublications.values {
                let src: String? = pub.source == .camera ? Self.sourceCamera : pub.source == .screenShareVideo ? Self.sourceShare : nil
                if let src, (pub as? RemoteTrackPublication)?.isSubscribed == true, !pub.isMuted { remote.append(annotTrackKey(identity: pid, source: src)) }
            }
        }
        session.syncRemoteSurfaces(keys: remote)
        // iOS cannot draw over other apps while sharing (broadcast extension): say so, per desktop's overlay protocol.
        let next = [Self.attrCaptured: "", Self.attrOverlay: sharing ? "off" : ""]
        if next != lastAttrs {
            lastAttrs = next
            Task { try? await call.room.localParticipant.set(attributes: next) }
        }
        pump()
    }

    // UI reads
    func state() -> AnnotStateFfi { session.state(nowMs: now()) }
    func strokes(_ track: String, onlyBy: String?) -> [AnnotStrokeFfi] { session.strokes(track: track, nowMs: now(), onlyBy: onlyBy) }
    func visibleRequests() -> [AnnotRequestFfi] {
        session.visibleRequests(present: ShareAudioHelper.people(call.room.remoteParticipants.values.compactMap { $0.identity?.stringValue }), nowMs: now())
    }
    func nameOf(_ identity: String) -> String { call.tiles.first { $0.id == identity && !$0.isLocal }?.name ?? "Someone" }
    private func attr(_ identity: String, _ key: String) -> String? {
        call.room.remoteParticipants.values.first { $0.identity?.stringValue == identity }?.attributes[key]
    }
    func overlayCaptured(_ identity: String) -> Bool { attr(identity, Self.attrCaptured) == "1" }
    func overlayState(_ identity: String) -> String? { attr(identity, Self.attrOverlay).flatMap { $0 == "choose" || $0 == "off" ? $0 : nil } }

    // actions
    func requestAccess(_ t: String) { session.requestAccess(track: t, nowMs: now()); pump() }
    func grant(_ t: String, _ id: String) { session.grant(track: t, identity: id, nowMs: now()); pump() }
    func deny(_ t: String, _ id: String) { session.deny(track: t, identity: id, nowMs: now()); pump() }
    func revoke(_ t: String, _ id: String) { session.revoke(track: t, identity: id, nowMs: now()); pump() }
    func revokeAllFrom(_ id: String) { _ = session.revokeAllFrom(identity: id, nowMs: now()); pump() }
    func grantOnOwnedSurface(_ id: String) { _ = session.grantOnOwnedSurface(identity: id, nowMs: now()); pump() }
    func setEnabled(_ on: Bool) { session.setEnabled(enabled: on); pump() }
    func setColor(_ c: String) { session.setColor(color: c); pump() }
    func consumeApproval(_ t: String) -> Bool { let r = session.consumeApproval(track: t, nowMs: now()); pump(); return r }
    func begin(_ t: String, _ x: Double, _ y: Double) -> String? { let r = session.beginStroke(track: t, x: x, y: y, nowMs: now()); pump(); return r }
    func append(_ t: String, _ id: String, _ x: Double, _ y: Double) -> Bool { let r = session.appendPoint(track: t, id: id, x: x, y: y, nowMs: now()); pump(); return r }
    func end(_ t: String, _ id: String) { session.endStroke(track: t, id: id, nowMs: now()); pump() }

    func stop() {
        tick?.cancel(); flushTask?.cancel()
        session.flushAll(nowMs: now())
        session.reset()
        if Self.current === self { Self.current = nil }
    }
}

extension Notification.Name { static let annotationTransportChanged = Notification.Name("annotationTransportChanged") }
