import AudioToolbox
import Foundation

/// iPhone share audio, sample path (docs/specs/ios-share-audio-fork.md): the ReplayKit `.audioApp` samples the broadcast extension
/// sends become the 48 kHz mono Int16 the helper connection's audio device wants, through a small jitter buffer. Pure Foundation
/// (no LiveKit), so every rule is a unit test.
enum ShareAudioPCM {
    static let rate = 48_000
    static let bufferFrames = 480 // 10 ms, what the audio device delivers per tick

    /// Raw `.audioApp` sample -> 48 kHz mono Int16. Understands linear PCM of 16 / 32-bit integer or 32 / 64-bit float, either byte
    /// order (ReplayKit's app audio is usually big-endian packed Int16), interleaved or planar, 1...N channels, any sample rate.
    /// Channels are averaged; resampling is linear interpolation with the fractional position and the last input sample carried
    /// across packets, so a stream cut into packets comes out identical to the same stream in one piece.
    struct Converter {
        private var pos = 0.0          // read position in input samples; the previous packet's last sample sits at -1
        private var last: Float = 0
        private var lastRate = 0.0

        mutating func reset() { pos = 0; last = 0; lastRate = 0 }

        mutating func convert(format: AudioStreamBasicDescription, frames: Int, data: Data) -> [Int16] {
            guard let input = Self.mono(format: format, frames: frames, data: data), !input.isEmpty else { return [] }
            let inRate = format.mSampleRate
            if inRate != lastRate { pos = 0; last = input[0]; lastRate = inRate } // format change: start clean (no interpolation across it)
            let step = inRate / Double(ShareAudioPCM.rate)
            var out = [Int16]()
            out.reserveCapacity(Int(Double(input.count) / step) + 2)
            let n = input.count
            while true {
                let i = Int(pos.rounded(.down))
                if i + 1 >= n { break }
                let frac = Float(pos - Double(i))
                let s0 = i < 0 ? last : input[i]
                let s1 = input[i + 1]
                out.append(Self.int16(s0 + (s1 - s0) * frac))
                pos += step
            }
            pos -= Double(n)
            last = input[n - 1]
            return out
        }

        static func int16(_ f: Float) -> Int16 {
            let c = max(-1, min(1, f.isNaN ? 0 : f))
            return Int16((c * 32767).rounded())
        }

        /// Channel-averaged Float samples in -1...1 at the stream's own rate; nil when the format is not one we understand.
        static func mono(format f: AudioStreamBasicDescription, frames: Int, data: Data) -> [Float]? {
            guard f.mFormatID == kAudioFormatLinearPCM, f.mSampleRate >= 8000, f.mSampleRate <= 192_000, frames > 0 else { return nil }
            let ch = Int(f.mChannelsPerFrame), bits = Int(f.mBitsPerChannel)
            guard ch >= 1, ch <= 8, bits % 8 == 0, bits > 0 else { return nil }
            let bytes = bits / 8
            let isFloat = f.mFormatFlags & kAudioFormatFlagIsFloat != 0
            let big = f.mFormatFlags & kAudioFormatFlagIsBigEndian != 0
            let planar = f.mFormatFlags & kAudioFormatFlagIsNonInterleaved != 0
            switch (isFloat, bytes) { case (false, 2), (false, 4), (true, 4), (true, 8): break; default: return nil }
            // How far the bytes really reach: never read past what arrived, whatever the header claims.
            let available = data.count / (bytes * ch)
            let n = min(frames, available)
            guard n > 0 else { return nil }
            return data.withUnsafeBytes { raw -> [Float] in
                func sample(_ index: Int) -> Float {
                    let o = index * bytes
                    var v: UInt64 = 0
                    if big { for k in 0..<bytes { v = (v << 8) | UInt64(raw[o + k]) } }
                    else { for k in (0..<bytes).reversed() { v = (v << 8) | UInt64(raw[o + k]) } }
                    switch (isFloat, bytes) {
                    case (false, 2): return Float(Int16(truncatingIfNeeded: v)) / 32768
                    case (false, 4): return Float(Int32(truncatingIfNeeded: v)) / 2_147_483_648
                    case (true, 4): return Float(bitPattern: UInt32(truncatingIfNeeded: v))
                    default: return Float(Double(bitPattern: v))
                    }
                }
                var out = [Float](repeating: 0, count: n)
                for i in 0..<n {
                    var sum: Float = 0
                    for c in 0..<ch { sum += sample(planar ? c * (data.count / bytes / ch) + i : i * ch + c) }
                    out[i] = sum / Float(ch)
                }
                return out
            }
        }
    }

    /// Bounded jitter buffer between the extension's clock (packets arrive in bursts) and the device's 10 ms tick.
    /// Not primed: delivers silence until `prefill` samples wait (20 ms). Primed: real samples; an underrun delivers silence and
    /// re-primes. Over `maxFill` (300 ms: drift, or the burst after the app was suspended) the OLDEST audio is dropped down to
    /// `trimTo` (100 ms), so latency never grows unbounded and a stall is a gap, never a pile-up.
    struct Ring {
        static let prefill = 960
        static let maxFill = 14_400
        static let trimTo = 4_800
        private var buf = [Int16]()
        private var head = 0
        private(set) var primed = false
        private(set) var dropped = 0
        private(set) var underruns = 0
        private(set) var written = 0

        var fill: Int { buf.count - head }

        mutating func write(_ samples: [Int16]) {
            guard !samples.isEmpty else { return }
            buf.append(contentsOf: samples)
            written += samples.count
            if fill > Self.maxFill {
                let drop = fill - Self.trimTo
                head += drop; dropped += drop
            }
            if head > 48_000 { buf.removeFirst(head); head = 0 } // compact now and then
        }

        /// Fills `frames` samples (real or zeros). True = real audio.
        mutating func read(into dst: UnsafeMutablePointer<Int16>, frames: Int) -> Bool {
            if !primed, fill >= Self.prefill { primed = true }
            guard primed, fill >= frames else {
                if primed { primed = false; underruns += 1 }
                dst.update(repeating: 0, count: frames)
                return false
            }
            buf.withUnsafeBufferPointer { src in
                for i in 0..<frames { dst[i] = src[head + i] }
            }
            head += frames
            if head > 48_000 { buf.removeFirst(head); head = 0 }
            return true
        }

        mutating func clear() { buf.removeAll(); head = 0; primed = false }
    }

    /// The glue the helper connection owns: `ingest` from the broadcast receiver's thread, `pull` from the audio device's pacing thread.
    final class Feed: @unchecked Sendable {
        private let lock = NSLock()
        private var converter = Converter()
        private var ring = Ring()
        private var packets = 0
        private var unreadable = 0

        func ingest(format: AudioStreamBasicDescription, frames: Int, data: Data) {
            lock.lock(); defer { lock.unlock() }
            packets += 1
            let out = converter.convert(format: format, frames: frames, data: data)
            if out.isEmpty { unreadable += 1 } else { ring.write(out) }
        }

        func pull(_ dst: UnsafeMutablePointer<Int16>, _ frames: Int) {
            lock.lock(); defer { lock.unlock() }
            _ = ring.read(into: dst, frames: frames)
        }

        func reset() { lock.lock(); converter.reset(); ring.clear(); lock.unlock() }

        var stats: (packets: Int, unreadable: Int, written: Int, dropped: Int, underruns: Int, fill: Int) {
            lock.lock(); defer { lock.unlock() }
            return (packets, unreadable, ring.written, ring.dropped, ring.underruns, ring.fill)
        }
    }
}
