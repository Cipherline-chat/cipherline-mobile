import Foundation
import cl_ffiFFI // core/cl-audio-ffi/include/cl_audio.h (the cla_share_* functions)

/// Swift side of `core/cl-audio-ffi/src/share_mix.rs`: the screen-share sound of the MIXED fallback, added to the outgoing voice frame AFTER all voice
/// processing (see `CaptureStageOrder`). The producer is the broadcast hand-off (`ShareAudioMixedFeed.ingest`, LiveKit's receive task), the consumer
/// is the capture post-processing hook (`VoiceProcessor`, the audio thread). Lock-free inside the mixer; no allocation after `init`.
final class ShareMixer: @unchecked Sendable {
    private let h: OpaquePointer

    /// `primeMs`: audio that must be waiting before mixing starts (the extension delivers ~20 ms bursts; the hook takes 10 ms every 10 ms).
    init?(primeMs: UInt32 = 60) {
        guard let p = cla_share_new(primeMs) else { return nil }
        h = p
    }
    deinit { cla_share_free(h) }

    /// Mono 48 kHz (or any 8..96 kHz) Int16, from one thread.
    func push(_ s: [Int16], rate: Int = ShareAudioPCM.rate) {
        s.withUnsafeBufferPointer { b in if let base = b.baseAddress { cla_share_push_s16(h, base, UInt32(b.count), UInt32(rate)) } }
    }
    /// Audio thread: add the share sound to `count` FloatS16 samples at `rate` Hz in place. False = the frame was left exactly as it was.
    @discardableResult
    func mix(_ p: UnsafeMutablePointer<Float>, count: Int, rate: Int) -> Bool { cla_share_mix_s16(h, p, UInt32(count), UInt32(rate)) == 1 }
    func reset() { cla_share_reset(h) }
    /// pushed, dropped (ring full), mixed frames, underruns, stale dropped, clipped frames.
    func stats() -> [UInt32] {
        var w = [UInt32](repeating: 0, count: Int(CLA_SHARE_STATS_WORDS))
        cla_share_stats(h, &w)
        return w
    }
}

/// The current share mixer, if a mixed share is live. The audio thread takes a strong reference for one frame (tiny critical section), so a
/// mixer being replaced or dropped is never freed under a running `mix`.
final class ShareMixing: @unchecked Sendable {
    static let shared = ShareMixing()
    private let lock = NSLock()
    private var current: ShareMixer?

    func attach(_ m: ShareMixer) { lock.lock(); current = m; lock.unlock() }
    func detach(_ m: ShareMixer) { lock.lock(); if current === m { current = nil }; lock.unlock() }
    var isActive: Bool { lock.lock(); defer { lock.unlock() }; return current != nil }

    /// The last stage of every capture frame (`VoiceProcessor.audioProcessingProcess`). A frame of `frames` floats is `frames * 100` Hz.
    func mix(_ p: UnsafeMutablePointer<Float>, frames: Int) {
        lock.lock(); let m = current; lock.unlock()
        m?.mix(p, count: frames, rate: frames * 100)
    }
}

#if DEBUG
import AudioToolbox

/// DEBUG builds only (compiled out of Release; the variable does not exist there either): `SIMCTL_CHILD_CL_DEV_SHAREMIX_SELFTEST=1` runs, at launch and with
/// no call, the REAL Swift glue + Rust engine on synthetic audio: the share feed (ReplayKit-shaped 44.1 kHz stereo big-endian Int16 packets through the real
/// converter), the real `AudioEngine` (Light noise suppression + AGC, manual gate SHUT on room noise), `CaptureStageOrder` and `ShareMixing`. It logs
/// `[share-audio] MIXORDER ... PASS|FAIL`.
enum ShareMixSelfTest {
    static func run() {
        guard DevHooks.env["CL_DEV_SHAREMIX_SELFTEST"] != nil else { return }
        DispatchQueue.global(qos: .userInitiated).async {
            guard let eng = AudioEngine() else { NSLog("[share-audio] MIXORDER FAIL: engine unavailable"); return }
            _ = eng.setSettings(noise: 1, autoGain: true, manualGainDb: 0)
            eng.setGate(enabled: true, thresholdDb: -20)
            func rms(_ x: ArraySlice<Float>) -> Float { (x.reduce(0) { $0 + $1 * $1 } / Float(max(x.count, 1))).squareRoot() }
            func db(_ r: Float) -> Float { 20 * log10(max(r, 1e-9) / 32768) }
            var seed: UInt64 = 12345
            func noise() -> Float { seed = seed &* 6364136223846793005 &+ 1442695040888963407; return (Float(seed >> 40) / Float(1 << 24) - 0.5) * 60 } // about -60 dBFS (FloatS16)
            // 1. the same noise with NO share: what the shut gate leaves
            var micOnlyPeak: Float = 0
            for k in 0..<60 {
                var f = (0..<480).map { _ in noise() }
                f.withUnsafeMutableBufferPointer { p in CaptureStageOrder.run(voice: { _ = eng.process(p.baseAddress!, count: 480) }, share: { ShareMixing.shared.mix(p.baseAddress!, frames: 480) }) }
                if k >= 40 { micOnlyPeak = max(micOnlyPeak, f.map { abs($0) }.max() ?? 0) }
            }
            // 2. with a live feed: 1 kHz tone, 44.1 kHz stereo big-endian Int16, 1024-frame packets
            let feed = ShareAudioMixedFeed()
            let asbd = AudioStreamBasicDescription(mSampleRate: 44_100, mFormatID: kAudioFormatLinearPCM,
                mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsBigEndian | kAudioFormatFlagIsPacked,
                mBytesPerPacket: 4, mFramesPerPacket: 1, mBytesPerFrame: 4, mChannelsPerFrame: 2, mBitsPerChannel: 16, mReserved: 0)
            var out: [Float] = []
            var inPos = 0.0
            for k in 0..<200 {
                // a packet every ~21 ms (two hook frames), like a ReplayKit burst
                if k % 2 == 0 {
                    var d = Data(capacity: 1024 * 4)
                    for i in 0..<1024 {
                        let s = Int16(3000 * sin(2 * Double.pi * 1000 * (inPos + Double(i)) / 44_100))
                        withUnsafeBytes(of: s.bigEndian) { d.append(contentsOf: $0) }; withUnsafeBytes(of: s.bigEndian) { d.append(contentsOf: $0) }
                    }
                    inPos += 1024
                    feed.ingest(format: asbd, frames: 1024, data: d)
                }
                var f = (0..<480).map { _ in noise() }
                f.withUnsafeMutableBufferPointer { p in CaptureStageOrder.run(voice: { _ = eng.process(p.baseAddress!, count: 480) }, share: { ShareMixing.shared.mix(p.baseAddress!, frames: 480) }) }
                if k >= 100 { out.append(contentsOf: f) }
            }
            let want = Float(20 * log10(3000.0 / 32768.0 / 2.0.squareRoot())) // dBFS of a 3000-peak sine
            let got = db(rms(out[...]))
            let s = feed.packets
            let ok = abs(got - want) < 0.6 && micOnlyPeak < 2 && feed.unreadable == 0
            NSLog("[share-audio] MIXORDER share tone \(String(format: "%.2f", got)) dBFS (expected \(String(format: "%.2f", want))) through a SHUT gate; mic alone under the same gate peaks at \(micOnlyPeak); packets=\(s) unreadable=\(feed.unreadable) \(ok ? "PASS" : "FAIL")")
        }
    }
}
#endif
