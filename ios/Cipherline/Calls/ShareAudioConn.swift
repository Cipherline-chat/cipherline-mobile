import AVFoundation
import Foundation
import LiveKit

/// The phone's SECOND LiveKit connection, used only to send the screen share's audio (docs/specs/share-audio-connection.md,
/// docs/specs/ios-share-audio-fork.md; Android `ShareAudioConn.kt`).
///
/// It is a separate `Room` on its OWN peer-connection factory whose audio device is `ExternalAudioSource` (vendored LiveKit patch):
/// the broadcast extension's app audio goes in, nothing is ever recorded from the microphone, and the call's own audio device,
/// audio session, mute state and E2EE are never touched. Properties (all required):
///  - E2EE with the SAME call key (mirrored on every rotation); refuses to connect without it: there is no unencrypted path.
///  - Publish-only: the grant allows `screenShareAudio` only (no subscribe / data / video); `autoSubscribe` is off.
///  - Its own delegate: a helper failure is reported to `onLost` and can never end or alter the call.
///  - `stop()` is idempotent and takes the helper apart in `ShareAudioTeardown.order`.
@MainActor
final class ShareAudioConn: NSObject, RoomDelegate {
    private let feed = ShareAudioPCM.Feed()
    private var source: ExternalAudioSource?
    private var room: Room?
    private var keyProvider: BaseKeyProvider?
    private var stopped = false
    private var live = false
    private let onLost: @MainActor () -> Void

    init(onLost: @escaping @MainActor () -> Void) { self.onLost = onLost }

    var isLive: Bool { live && !stopped }
    /// Numbers of the sample feed so far (nil once stopped): for the "Last screen share" record.
    var feedStats: (packets: Int, unreadable: Int, written: Int, dropped: Int, underruns: Int, fill: Int)? { stopped ? nil : feed.stats }

    /// Connect and publish. Throws on any failure (the caller leaves share audio off; the call is unaffected).
    func start(grant: ShareAudioGrant, target: String, key: Data, ringIndex: Int32) async throws {
        let slots = ShareAudioKeys.slots(raw: key, ringIndex: ringIndex)
        guard !slots.isEmpty else { throw Failure.noKey }
        // Same provider settings as the call's own (CallRoom.keyProvider): shared key, HKDF, index-addressed.
        let kp = BaseKeyProvider(options: KeyProviderOptions(
            sharedKey: true, ratchetSalt: "LKFrameEncryptionKey".data(using: .utf8)!, ratchetWindowSize: 0, failureTolerance: -1,
            keyRingSize: 16, discardFrameWhenCryptorNotReady: true, keyDerivationAlgorithm: .hkdf))
        for s in slots { kp.setKey(keyData: key, index: s) }
        let feed = self.feed
        let src = ExternalAudioSource(pull: { dst, frames in feed.pull(dst, frames) })
        let r = Room(delegate: self, roomOptions: RoomOptions(adaptiveStream: false, dynacast: false,
                                                              encryptionOptions: EncryptionOptions(keyProvider: kp), externalAudioSource: src))
        keyProvider = kp; source = src; room = r
        let before = Self.sessionLine()
        do {
            try await r.connect(url: target, token: grant.token, connectOptions: ConnectOptions(autoSubscribe: false))
            guard !stopped else { throw Failure.stopped }
            guard r.e2eeManager != nil else { throw Failure.noE2ee } // never publish a plain stream
            let track = await LocalAudioTrack.createExternalSourceTrack(source: src)
            ShareAudioTap.shared.attach { [feed] p in feed.ingest(format: p.format, frames: p.frames, data: p.data) }
            let pub = try await r.localParticipant.publish(audioTrack: track, options: AudioPublishOptions(
                name: "screen-audio", encoding: AudioEncoding(maxBitrate: 64_000), dtx: false, red: false))
            guard !stopped else { throw Failure.stopped }
            live = true
            ShareDiag.shared.update("helper track published (encrypted)") { $0.helperPublished = true; $0.helperE2ee = true }
            NSLog("[share-audio] helper published sid=\(pub.sid.stringValue.suffix(6)) source=\(pub.source) e2ee=true; session before=\(before) after=\(Self.sessionLine())")
        } catch {
            NSLog("[share-audio] helper start failed: \(error)")
            // Card: the KIND of failure only (a number / a type name), never the message (it can carry the address).
            let kind = (error as? LiveKitError).map { "livekit error \($0.type.rawValue)" } ?? "\(type(of: error))"
            ShareDiag.shared.update("helper connect failed: \(kind)") { _ in }
            await stop()
            throw error
        }
    }

    enum Failure: Error { case noKey, noE2ee, stopped }

    /// Mirror every call-key install / rotation so the helper's frames stay decryptable by the viewers.
    func setKey(_ raw: Data, ringIndex: Int32) {
        guard !stopped, let kp = keyProvider else { return }
        for s in ShareAudioKeys.slots(raw: raw, ringIndex: ringIndex) { kp.setKey(keyData: raw, index: s) }
    }

    /// Idempotent; helper only (never the call's own room).
    func stop() async {
        guard !stopped else { return }
        stopped = true; live = false
        for step in ShareAudioTeardown.order {
            switch step {
            case .detachTap: ShareAudioTap.shared.detach()
            case .clearFeed: feed.reset()
            case .disconnectRoom: if let r = room { await r.disconnect() }
            case .releaseSource: source?.release()
            }
        }
        let s = feed.stats
        ShareDiag.shared.update("helper stopped") { r in
            r.helperPackets = max(r.helperPackets, s.packets); r.helperUnreadable = max(r.helperUnreadable, s.unreadable)
            r.helperSamples = max(r.helperSamples, s.written); r.helperDropped = max(r.helperDropped, s.dropped); r.helperUnderruns = max(r.helperUnderruns, s.underruns)
        }
        NSLog("[share-audio] helper stopped: packets=\(s.packets) unreadable=\(s.unreadable) samples=\(s.written) dropped=\(s.dropped) underruns=\(s.underruns)")
        room = nil; source = nil; keyProvider = nil
    }

    /// For logs: proof the helper does not move the shared audio session.
    nonisolated static func sessionLine() -> String {
        let s = AVAudioSession.sharedInstance()
        return "\(s.category.rawValue)/\(s.mode.rawValue)/\(s.categoryOptions.rawValue)"
    }

    // MARK: RoomDelegate (private: a helper event never reaches the call)

    nonisolated func room(_ room: Room, didDisconnectWithError error: LiveKitError?) {
        Task { @MainActor in self.handleLost("error \(String(describing: error))") }
    }

    nonisolated func room(_ room: Room, didUpdateConnectionState connectionState: ConnectionState, from oldConnectionState: ConnectionState) {
        guard connectionState == .disconnected else { return }
        Task { @MainActor in self.handleLost("disconnected") }
    }

    private func handleLost(_ why: String) {
        guard !stopped, live else { return }
        live = false
        NSLog("[share-audio] helper connection lost: \(why)")
        onLost()
    }
}
