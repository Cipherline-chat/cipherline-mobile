import AudioToolbox
import XCTest

/// iPhone share audio, sample path: ReplayKit `.audioApp` bytes -> 48 kHz mono Int16 -> jitter buffer.
final class ShareAudioPCMTests: XCTestCase {
    private func asbd(rate: Double, channels: UInt32, bits: UInt32, flags: AudioFormatFlags) -> AudioStreamBasicDescription {
        let planar = flags & kAudioFormatFlagIsNonInterleaved != 0
        let bytes = bits / 8
        let bpf = planar ? bytes : bytes * channels
        return AudioStreamBasicDescription(mSampleRate: rate, mFormatID: kAudioFormatLinearPCM, mFormatFlags: flags, mBytesPerPacket: bpf,
                                           mFramesPerPacket: 1, mBytesPerFrame: bpf, mChannelsPerFrame: channels, mBitsPerChannel: bits, mReserved: 0)
    }
    private let int16BE: AudioFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked | kAudioFormatFlagIsBigEndian // 14: what ReplayKit sends
    private let int16LE: AudioFormatFlags = kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked

    private func data16(_ v: [Int16], bigEndian: Bool) -> Data {
        var d = Data()
        for s in v { let u = UInt16(bitPattern: s); d.append(contentsOf: bigEndian ? [UInt8(u >> 8), UInt8(u & 0xff)] : [UInt8(u & 0xff), UInt8(u >> 8)]) }
        return d
    }
    private func sine(_ n: Int, hz: Double, rate: Double, amp: Double = 0.5) -> [Int16] {
        (0..<n).map { Int16((sin(2 * .pi * hz * Double($0) / rate) * amp * 32767).rounded()) }
    }

    func testBigEndianStereoInt16At44100BecomesMono48k() {
        // 44.1 kHz stereo (L = R = a 1 kHz tone), big-endian packed: exactly what ReplayKit's .audioApp looks like.
        let n = 4410 // 100 ms
        let mono = sine(n, hz: 1000, rate: 44100)
        var inter = [Int16](); for s in mono { inter += [s, s] }
        var c = ShareAudioPCM.Converter()
        let out = c.convert(format: asbd(rate: 44100, channels: 2, bits: 16, flags: int16BE), frames: n, data: data16(inter, bigEndian: true))
        XCTAssertEqual(Double(out.count), 4800, accuracy: 4, "100 ms in = ~100 ms out at 48 kHz")
        // Same tone, same level: count upward zero crossings = cycles (1 kHz x 0.1 s = 100).
        var crossings = 0; for i in 1..<out.count where out[i - 1] < 0 && out[i] >= 0 { crossings += 1 }
        XCTAssertEqual(crossings, 100, accuracy: 1)
        XCTAssertEqual(Double(out.map { abs(Int($0)) }.max() ?? 0), 0.5 * 32767, accuracy: 600)
    }

    func testLittleEndianIsTheSameAsBigEndian() {
        let v = sine(960, hz: 440, rate: 48000)
        var a = ShareAudioPCM.Converter(), b = ShareAudioPCM.Converter()
        let oa = a.convert(format: asbd(rate: 48000, channels: 1, bits: 16, flags: int16LE), frames: 960, data: data16(v, bigEndian: false))
        let ob = b.convert(format: asbd(rate: 48000, channels: 1, bits: 16, flags: int16BE), frames: 960, data: data16(v, bigEndian: true))
        XCTAssertEqual(oa, ob)
        XCTAssertFalse(oa.isEmpty)
    }

    func testSameRateIsLosslessAndPacketsJoinSeamlessly() {
        let v = sine(4800, hz: 300, rate: 48000)
        let fmt = asbd(rate: 48000, channels: 1, bits: 16, flags: int16LE)
        var whole = ShareAudioPCM.Converter()
        let all = whole.convert(format: fmt, frames: v.count, data: data16(v, bigEndian: false))
        // Cut into odd-sized packets: same output as the whole stream (carried phase + last sample).
        var cut = ShareAudioPCM.Converter(), joined = [Int16]()
        var i = 0
        for size in [1, 7, 480, 333, 1000, 2979] { let end = min(i + size, v.count); joined += cut.convert(format: fmt, frames: end - i, data: data16(Array(v[i..<end]), bigEndian: false)); i = end }
        XCTAssertEqual(i, v.count)
        XCTAssertEqual(joined, all)
        // And it is the input itself, one sample late at the tail (nothing resampled, nothing lost in the middle).
        XCTAssertEqual(Array(all.prefix(v.count - 1)), Array(v.prefix(v.count - 1)))
    }

    func testPacketCutsDoNotChangeAResampledStream() {
        let v = sine(8820, hz: 700, rate: 44100)
        let fmt = asbd(rate: 44100, channels: 1, bits: 16, flags: int16LE)
        var whole = ShareAudioPCM.Converter()
        let all = whole.convert(format: fmt, frames: v.count, data: data16(v, bigEndian: false))
        var cut = ShareAudioPCM.Converter(), joined = [Int16](), i = 0
        for size in [100, 441, 1, 2000, 3000, 3278] { let end = min(i + size, v.count); joined += cut.convert(format: fmt, frames: end - i, data: data16(Array(v[i..<end]), bigEndian: false)); i = end }
        XCTAssertEqual(joined, all)
    }

    func testFloat32PlanarStereoIsAveraged() {
        // Planar: all of L, then all of R. L = +0.5, R = -0.25 -> mono +0.125.
        let n = 480
        var d = Data()
        for _ in 0..<n { var f: Float = 0.5; withUnsafeBytes(of: &f) { d.append(contentsOf: $0) } }
        for _ in 0..<n { var f: Float = -0.25; withUnsafeBytes(of: &f) { d.append(contentsOf: $0) } }
        let flags: AudioFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked | kAudioFormatFlagIsNonInterleaved
        var c = ShareAudioPCM.Converter()
        let out = c.convert(format: asbd(rate: 48000, channels: 2, bits: 32, flags: flags), frames: n, data: d)
        XCTAssertEqual(out.count, n - 1)
        XCTAssertTrue(out.allSatisfy { abs(Int($0) - Int(0.125 * 32767)) <= 1 })
    }

    func testLoudInputClipsInsteadOfWrapping() {
        var d = Data()
        for _ in 0..<64 { var f: Float = 3.0; withUnsafeBytes(of: &f) { d.append(contentsOf: $0) } }
        var c = ShareAudioPCM.Converter()
        let out = c.convert(format: asbd(rate: 48000, channels: 1, bits: 32, flags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked), frames: 64, data: d)
        XCTAssertTrue(out.allSatisfy { $0 == 32767 })
        XCTAssertEqual(ShareAudioPCM.Converter.int16(.nan), 0)
    }

    func testUnknownOrHostileFormatsProduceNothing() {
        var c = ShareAudioPCM.Converter()
        let bytes = Data(repeating: 1, count: 64)
        var f = asbd(rate: 48000, channels: 1, bits: 16, flags: int16LE)
        f.mFormatID = kAudioFormatMPEG4AAC
        XCTAssertTrue(c.convert(format: f, frames: 32, data: bytes).isEmpty, "compressed")
        XCTAssertTrue(c.convert(format: asbd(rate: 48000, channels: 1, bits: 24, flags: int16LE), frames: 21, data: bytes).isEmpty, "24-bit")
        XCTAssertTrue(c.convert(format: asbd(rate: 48000, channels: 0, bits: 16, flags: int16LE), frames: 32, data: bytes).isEmpty, "no channels")
        XCTAssertTrue(c.convert(format: asbd(rate: 0, channels: 1, bits: 16, flags: int16LE), frames: 32, data: bytes).isEmpty, "rate 0")
        XCTAssertTrue(c.convert(format: asbd(rate: 48000, channels: 1, bits: 16, flags: int16LE), frames: 32, data: Data()).isEmpty, "no bytes")
        XCTAssertTrue(c.convert(format: asbd(rate: 48000, channels: 1, bits: 16, flags: int16LE), frames: 0, data: bytes).isEmpty, "no frames")
    }

    func testHeaderClaimingMoreFramesThanArrivedNeverReadsPastTheData() {
        var c = ShareAudioPCM.Converter()
        let out = c.convert(format: asbd(rate: 48000, channels: 2, bits: 16, flags: int16LE), frames: 100_000, data: Data(repeating: 0, count: 40))
        XCTAssertEqual(out.count, 9) // 40 bytes = 10 stereo frames
    }

    func testFormatChangeMidStreamRestartsCleanly() {
        var c = ShareAudioPCM.Converter()
        _ = c.convert(format: asbd(rate: 44100, channels: 1, bits: 16, flags: int16LE), frames: 441, data: data16(sine(441, hz: 100, rate: 44100), bigEndian: false))
        let out = c.convert(format: asbd(rate: 48000, channels: 1, bits: 16, flags: int16LE), frames: 480, data: data16(sine(480, hz: 100, rate: 48000), bigEndian: false))
        XCTAssertEqual(out.count, 479)
    }

    // MARK: Ring

    private func read(_ r: inout ShareAudioPCM.Ring, _ n: Int = 480) -> ([Int16], Bool) {
        let p = UnsafeMutablePointer<Int16>.allocate(capacity: n); defer { p.deallocate() }
        let real = r.read(into: p, frames: n)
        return (Array(UnsafeBufferPointer(start: p, count: n)), real)
    }

    func testRingIsSilentUntilPrimedThenPlaysInOrder() {
        var r = ShareAudioPCM.Ring()
        r.write(Array(repeating: 7, count: 480)) // < prefill (960): not yet
        var (b, real) = read(&r)
        XCTAssertFalse(real); XCTAssertTrue(b.allSatisfy { $0 == 0 })
        r.write((0..<1000).map { Int16($0) }) // fill 1480 >= prefill
        (b, real) = read(&r)
        XCTAssertTrue(real)
        XCTAssertEqual(Array(b.prefix(3)), [7, 7, 7])
    }

    func testRingUnderrunGivesSilenceAndReprimes() {
        var r = ShareAudioPCM.Ring()
        r.write(Array(repeating: 1, count: 1000))
        XCTAssertTrue(read(&r).1)       // 520 left
        XCTAssertTrue(read(&r).1)       // 40 left
        let (b, real) = read(&r)        // underrun
        XCTAssertFalse(real); XCTAssertTrue(b.allSatisfy { $0 == 0 })
        XCTAssertEqual(r.underruns, 1)
        r.write(Array(repeating: 2, count: 500)) // 540 < prefill: stays silent (re-priming)
        XCTAssertFalse(read(&r).1)
    }

    func testRingBoundsLatencyByDroppingTheOldest() {
        var r = ShareAudioPCM.Ring()
        r.write((0..<20_000).map { Int16(truncatingIfNeeded: $0) }) // 416 ms: over 300 ms
        XCTAssertEqual(r.fill, ShareAudioPCM.Ring.trimTo)
        XCTAssertEqual(r.dropped, 20_000 - ShareAudioPCM.Ring.trimTo)
        // What is kept is the NEWEST audio, in order.
        let (b, real) = read(&r)
        XCTAssertTrue(real)
        XCTAssertEqual(b[0], Int16(truncatingIfNeeded: 20_000 - ShareAudioPCM.Ring.trimTo))
        XCTAssertEqual(b[479], b[0] &+ 479)
    }

    func testRingNeverGrowsUnderSustainedOverproduction() {
        var r = ShareAudioPCM.Ring()
        for _ in 0..<2000 { r.write(Array(repeating: 1, count: 960)); _ = read(&r) } // writes 2x faster than reads
        XCTAssertLessThanOrEqual(r.fill, ShareAudioPCM.Ring.maxFill)
    }

    func testFeedEndToEndFromBigEndianStereoIsReadAsMono48k() {
        let f = ShareAudioPCM.Feed()
        let mono = sine(8820, hz: 500, rate: 44100)
        var inter = [Int16](); for s in mono { inter += [s, s] }
        f.ingest(format: asbd(rate: 44100, channels: 2, bits: 16, flags: int16BE), frames: 8820, data: data16(inter, bigEndian: true))
        let p = UnsafeMutablePointer<Int16>.allocate(capacity: 480); defer { p.deallocate() }
        f.pull(p, 480)
        XCTAssertTrue(UnsafeBufferPointer(start: p, count: 480).contains { $0 != 0 })
        XCTAssertEqual(f.stats.packets, 1); XCTAssertEqual(f.stats.unreadable, 0)
        f.ingest(format: asbd(rate: 44100, channels: 1, bits: 8, flags: int16LE), frames: 10, data: Data(repeating: 1, count: 10))
        XCTAssertEqual(f.stats.unreadable, 1)
        f.reset(); XCTAssertEqual(f.stats.fill, 0)
    }
}
