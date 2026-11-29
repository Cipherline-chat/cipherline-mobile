/*
 * Cipherline addition (DEBUG builds only; not compiled into Release). Apache-2.0, like the rest of the package.
 *
 * An in-process, serverless proof of the share-audio path: a tone is pulled through an `ExternalAudioSource` on its OWN factory,
 * sent over a real WebRTC peer connection (Opus, optionally frame-encrypted with AES-GCM exactly like the helper connection) to a
 * second peer connection on ANOTHER factory whose "speaker" is a PCM sink, and what comes out is measured. It touches neither the
 * microphone nor the process-wide factory / audio session, so it can run next to a live call and show the call is unaffected.
 */

#if os(iOS) && DEBUG

import AudioToolbox
import AVFoundation
import Foundation

internal import LiveKitWebRTC

public enum ExternalAudioLoopbackCheck {
    public struct Scenario: Sendable {
        public let name: String
        public let connected: Bool
        public let sentBuffers: Int
        public let receivedSamples: Int
        public let peak: Int
        public let hz: Double
        public let toneHeard: Bool
        public let expectedToneHeard: Bool
        public var ok: Bool { connected == true && toneHeard == expectedToneHeard }
    }

    public struct Report: Sendable {
        public var scenarios: [Scenario] = []
        public var sessionBefore = ""
        public var sessionAfter = ""
        public var ok: Bool { !scenarios.isEmpty && scenarios.allSatisfy(\.ok) && sessionBefore == sessionAfter }
        public var summary: String {
            scenarios.map { "\($0.name): connected=\($0.connected) sent=\($0.sentBuffers) rx=\($0.receivedSamples) peak=\($0.peak) hz=\(Int($0.hz)) tone=\($0.toneHeard) (want \($0.expectedToneHeard)) \($0.ok ? "OK" : "FAIL")" }
                .joined(separator: "\n") + "\nsession before=\(sessionBefore) after=\(sessionAfter) \(sessionBefore == sessionAfter ? "unchanged" : "CHANGED")"
        }
    }

    /// Runs plain, E2EE with the right key (tone must arrive) and E2EE with the wrong key (tone must NOT arrive). ~15 s.
    public static func run(toneHz: Double = 440, seconds: Double = 4) async -> Report {
        await withCheckedContinuation { (c: CheckedContinuation<Report, Never>) in
            DispatchQueue.global(qos: .userInitiated).async {
                var report = Report()
                report.sessionBefore = session()
                report.scenarios.append(scenario("plain", tone: toneHz, seconds: seconds, sendKey: nil, receiveKey: nil, expectTone: true))
                report.scenarios.append(scenario("e2ee-same-key", tone: toneHz, seconds: seconds, sendKey: key(1), receiveKey: key(1), expectTone: true))
                report.scenarios.append(scenario("e2ee-wrong-key", tone: toneHz, seconds: seconds, sendKey: key(1), receiveKey: key(2), expectTone: false))
                report.sessionAfter = session()
                c.resume(returning: report)
            }
        }
    }

    private static func key(_ seed: UInt8) -> Data { Data((0..<32).map { UInt8(truncatingIfNeeded: ($0 &* 7) &+ Int(seed) &* 31) }) }
    private static func session() -> String {
        let s = AVAudioSession.sharedInstance()
        return "\(s.category.rawValue)/\(s.mode.rawValue)/\(s.categoryOptions.rawValue)"
    }

    private static func provider(_ k: Data) -> BaseKeyProvider {
        let p = BaseKeyProvider(options: KeyProviderOptions(sharedKey: true, ratchetSalt: "LKFrameEncryptionKey".data(using: .utf8)!, ratchetWindowSize: 0,
                                                            failureTolerance: -1, keyRingSize: 16, discardFrameWhenCryptorNotReady: true, keyDerivationAlgorithm: .hkdf))
        p.setKey(keyData: k, index: 0)
        return p
    }

    // MARK: one scenario (blocking, on a GCD thread)

    private static func scenario(_ name: String, tone: Double, seconds: Double, sendKey: Data?, receiveKey: Data?, expectTone: Bool) -> Scenario {
        func fail(_ why: String) -> Scenario { Scenario(name: name + " [" + why + "]", connected: false, sentBuffers: 0, receivedSamples: 0, peak: 0, hz: 0, toneHeard: false, expectedToneHeard: expectTone) }

        // Sender: its OWN factory, audio device = the tone. Receiver: ANOTHER factory whose speaker is a PCM sink.
        let phase = PhaseBox()
        let source = ExternalAudioSource(pull: { dst, frames in
            let step = 2 * Double.pi * tone / 48_000
            var p = phase.value
            for i in 0..<frames { dst[i] = Int16(sin(p) * 0.5 * 32767); p += step }
            phase.value = p.truncatingRemainder(dividingBy: 2 * .pi)
        })
        let senderFactory = source.rtcFactory()
        let sink = SinkDevice()
        let receiverFactory = LKRTCPeerConnectionFactory(encoderFactory: RTC.encoderFactory, decoderFactory: RTC.decoderFactory, audioDevice: sink)

        let config = LKRTCConfiguration.liveKitDefault()
        let constraints = LKRTCMediaConstraints(mandatoryConstraints: nil, optionalConstraints: nil)
        let a = Peer(), b = Peer()
        guard let senderPC = senderFactory.peerConnection(with: config, constraints: constraints, delegate: a),
              let receiverPC = receiverFactory.peerConnection(with: config, constraints: constraints, delegate: b) else { return fail("pc") }
        a.remote = receiverPC; b.remote = senderPC

        let audioSource = senderFactory.audioSource(with: LKRTCMediaConstraints(mandatoryConstraints: nil, optionalConstraints: [
            "googEchoCancellation": "false", "googAutoGainControl": "false", "googNoiseSuppression": "false", "googHighpassFilter": "false", "googTypingNoiseDetection": "false"]))
        let track = senderFactory.audioTrack(with: audioSource, trackId: "loop-" + UUID().uuidString)
        guard let sender = senderPC.add(track, streamIds: ["loop"]) else { return fail("add") }

        nonisolated(unsafe) var senderCryptor: LKRTCFrameCryptor?
        nonisolated(unsafe) var receiverCryptor: LKRTCFrameCryptor?
        if let sendKey {
            senderCryptor = LKRTCFrameCryptor(factory: senderFactory, rtpSender: sender, participantId: "loop", algorithm: .aesGcm, keyProvider: provider(sendKey).rtcKeyProvider)
            senderCryptor?.enabled = true
        }
        nonisolated(unsafe) let receiverProvider = receiveKey.map(provider)
        b.onReceiver = { receiver in
            guard let receiverProvider else { return }
            receiverCryptor = LKRTCFrameCryptor(factory: receiverFactory, rtpReceiver: receiver, participantId: "loop", algorithm: .aesGcm, keyProvider: receiverProvider.rtcKeyProvider)
            receiverCryptor?.enabled = true
        }

        // Offer / answer, candidates after both descriptions are set.
        guard let offer = sync({ senderPC.offer(for: constraints, completionHandler: $0) }) else { return fail("offer") }
        if let e = syncError({ senderPC.setLocalDescription(offer, completionHandler: $0) }) { return fail("setLocal \(e.localizedDescription)") }
        if let e = syncError({ receiverPC.setRemoteDescription(offer, completionHandler: $0) }) { return fail("setRemote \(e.localizedDescription)") }
        guard let answer = sync({ receiverPC.answer(for: constraints, completionHandler: $0) }) else { return fail("answer") }
        if let e = syncError({ receiverPC.setLocalDescription(answer, completionHandler: $0) }) { return fail("setLocal(b) \(e.localizedDescription)") }
        if let e = syncError({ senderPC.setRemoteDescription(answer, completionHandler: $0) }) { return fail("setRemote(a) \(e.localizedDescription)") }
        a.flush(); b.flush()

        // Wait for connection (up to 8 s), then play the tone and measure the receiver's speaker.
        var connected = false
        for _ in 0..<80 { if senderPC.connectionState == .connected && receiverPC.connectionState == .connected { connected = true; break }; Thread.sleep(forTimeInterval: 0.1) }
        let measureStart = Date()
        Thread.sleep(forTimeInterval: seconds)
        let samples = sink.takeSamples(since: measureStart.addingTimeInterval(seconds * 0.4)) // skip the ramp-up
        let m = measure(samples, seconds: seconds * 0.6, tone: tone)
        let sent = source.deliveredBuffers

        // Teardown: cryptors first, then connections, then factories.
        senderCryptor?.enabled = false; receiverCryptor?.enabled = false
        senderCryptor = nil; receiverCryptor = nil
        senderPC.close(); receiverPC.close()
        a.remote = nil; b.remote = nil
        source.release()
        RTC.park(receiverFactory)
        sink.stop()
        return Scenario(name: name, connected: connected, sentBuffers: sent, receivedSamples: samples.count, peak: m.peak, hz: m.hz, toneHeard: m.heard, expectedToneHeard: expectTone)
    }

    private static func measure(_ s: [Int16], seconds: Double, tone: Double) -> (peak: Int, hz: Double, heard: Bool) {
        guard s.count > 480 else { return (0, 0, false) }
        let peak = s.map { abs(Int($0)) }.max() ?? 0
        var up = 0; for i in 1..<s.count where s[i - 1] < 0 && s[i] >= 0 { up += 1 }
        let hz = Double(up) / (Double(s.count) / 48_000)
        let heard = peak > 3000 && abs(hz - tone) < tone * 0.06
        return (peak, hz, heard)
    }

    private static func sync(_ call: (@escaping @Sendable (LKRTCSessionDescription?, Error?) -> Void) -> Void) -> LKRTCSessionDescription? {
        let sem = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var out: LKRTCSessionDescription?
        call { sd, _ in out = sd; sem.signal() }
        _ = sem.wait(timeout: .now() + 10)
        return out
    }

    private static func syncError(_ call: (@escaping @Sendable (Error?) -> Void) -> Void) -> Error? {
        let sem = DispatchSemaphore(value: 0)
        nonisolated(unsafe) var out: Error?
        call { e in out = e; sem.signal() }
        _ = sem.wait(timeout: .now() + 10)
        return out
    }

    private final class PhaseBox: @unchecked Sendable { var value = 0.0 }

    // MARK: peer connection delegate: trickle candidates to the other side once it can take them

    private final class Peer: NSObject, LKRTCPeerConnectionDelegate, @unchecked Sendable {
        private let lock = NSLock()
        private var pending: [LKRTCIceCandidate] = []
        private var ready = false
        var remote: LKRTCPeerConnection?
        var onReceiver: (@Sendable (LKRTCRtpReceiver) -> Void)?

        func flush() {
            lock.lock(); ready = true; let p = pending; pending = []; let r = remote; lock.unlock()
            for c in p { r?.add(c) { _ in } }
        }

        func peerConnection(_: LKRTCPeerConnection, didGenerate candidate: LKRTCIceCandidate) {
            lock.lock(); let go = ready; let r = remote; if !go { pending.append(candidate) }; lock.unlock()
            if go { r?.add(candidate) { _ in } }
        }
        func peerConnection(_: LKRTCPeerConnection, didAdd rtpReceiver: LKRTCRtpReceiver, streams: [LKRTCMediaStream]) { onReceiver?(rtpReceiver) }
        func peerConnectionShouldNegotiate(_: LKRTCPeerConnection) {}
        func peerConnection(_: LKRTCPeerConnection, didChange _: LKRTCSignalingState) {}
        func peerConnection(_: LKRTCPeerConnection, didAdd _: LKRTCMediaStream) {}
        func peerConnection(_: LKRTCPeerConnection, didRemove _: LKRTCMediaStream) {}
        func peerConnection(_: LKRTCPeerConnection, didChange _: LKRTCIceConnectionState) {}
        func peerConnection(_: LKRTCPeerConnection, didChange _: LKRTCIceGatheringState) {}
        func peerConnection(_: LKRTCPeerConnection, didRemove _: [LKRTCIceCandidate]) {}
        func peerConnection(_: LKRTCPeerConnection, didOpen _: LKRTCDataChannel) {}
    }

    // MARK: a "speaker" that keeps what is played

    private final class SinkDevice: NSObject, LKRTCAudioDevice, @unchecked Sendable {
        private let lock = NSLock()
        private var delegate: LKRTCAudioDeviceDelegate?
        private var initialized = false, playoutInit = false, playing = false, recInit = false, recording = false
        private var gen = 0
        private var stamped: [(Date, [Int16])] = []

        var deviceInputSampleRate: Double { 48_000 }
        var inputIOBufferDuration: TimeInterval { 0.01 }
        var inputNumberOfChannels: Int { 1 }
        var inputLatency: TimeInterval { 0 }
        var deviceOutputSampleRate: Double { 48_000 }
        var outputIOBufferDuration: TimeInterval { 0.01 }
        var outputNumberOfChannels: Int { 1 }
        var outputLatency: TimeInterval { 0 }
        var isInitialized: Bool { lock.lock(); defer { lock.unlock() }; return initialized }
        func initialize(with delegate: LKRTCAudioDeviceDelegate) -> Bool { lock.lock(); self.delegate = delegate; initialized = true; lock.unlock(); return true }
        func terminateDevice() -> Bool { stop(); return true }
        var isPlayoutInitialized: Bool { lock.lock(); defer { lock.unlock() }; return playoutInit }
        func initializePlayout() -> Bool { lock.lock(); playoutInit = true; lock.unlock(); return true }
        var isPlaying: Bool { lock.lock(); defer { lock.unlock() }; return playing }
        var isRecordingInitialized: Bool { lock.lock(); defer { lock.unlock() }; return recInit }
        func initializeRecording() -> Bool { lock.lock(); recInit = true; lock.unlock(); return true }
        var isRecording: Bool { lock.lock(); defer { lock.unlock() }; return recording }
        func startRecording() -> Bool { lock.lock(); recording = true; lock.unlock(); return true } // nothing is ever recorded
        func stopRecording() -> Bool { lock.lock(); recording = false; lock.unlock(); return true }

        func startPlayout() -> Bool {
            lock.lock(); guard !playing, let d = delegate else { let p = playing; lock.unlock(); return p }
            playing = true; gen += 1; let g = gen; lock.unlock()
            nonisolated(unsafe) let get = d.getPlayoutData
            let t = Thread { [weak self] in
                let frames = 480
                let buf = UnsafeMutablePointer<Int16>.allocate(capacity: frames); defer { buf.deallocate() }
                var next = Date()
                while let self, self.current(g) {
                    next += 0.01; let wait = next.timeIntervalSinceNow; if wait > 0 { Thread.sleep(forTimeInterval: wait) } else if wait < -0.1 { next = Date() }
                    var list = AudioBufferList(mNumberBuffers: 1, mBuffers: AudioBuffer(mNumberChannels: 1, mDataByteSize: UInt32(frames * 2), mData: buf))
                    var flags = AudioUnitRenderActionFlags()
                    var stamp = AudioTimeStamp(); stamp.mFlags = [.sampleTimeValid]
                    if get(&flags, &stamp, 0, UInt32(frames), &list) == noErr {
                        let copy = Array(UnsafeBufferPointer(start: buf, count: frames))
                        self.lock.lock(); self.stamped.append((Date(), copy)); self.lock.unlock()
                    }
                }
            }
            t.name = "chat.cipherline.loopback-sink"; t.start()
            return true
        }
        func stopPlayout() -> Bool { lock.lock(); playing = false; gen += 1; lock.unlock(); return true }
        private func current(_ g: Int) -> Bool { lock.lock(); defer { lock.unlock() }; return playing && gen == g }
        func stop() { lock.lock(); playing = false; recording = false; gen += 1; delegate = nil; lock.unlock() }
        func takeSamples(since: Date) -> [Int16] {
            lock.lock(); defer { lock.unlock() }
            return stamped.filter { $0.0 >= since }.flatMap { $0.1 }
        }
    }
}

#endif
