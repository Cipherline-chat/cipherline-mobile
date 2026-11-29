import AVFoundation
import AudioToolbox
import Foundation

// Twin of Android calls/EntranceAudio.kt: the platform half of custom entrance sounds (decode any file to mono PCM,
// encode a levelled clip to raw Opus packets with AudioToolbox, decode WebM-less raw PCM for playback). Levels, limits,
// the WebM mux and the wire format are the Rust core's (`entrance*` functions). iOS: written blind — not compiled.
// NOTE: AVAudioConverter can encode `kAudioFormatOpus` (iOS 11+) but cannot read WebM, so a received / own WebM is
// decoded by the core-independent path below only when the OS can open it; otherwise `decodeWebm` returns nil and the
// sound is skipped (the default plays instead). See docs/handoff/call-personal.md "iOS".

enum EntranceAudio {
    struct Pcm { let samples: [Int16]; let rate: Int; var seconds: Double { Double(samples.count) / Double(rate) } }
    struct Failure: Error { let code: String }

    /// Decode a picked file (security-scoped URL from `fileImporter`) in full, downmixed to mono s16.
    static func decode(url: URL, maxSeconds: Double) throws -> Pcm {
        let scoped = url.startAccessingSecurityScopedResource(); defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        guard let f = try? AVAudioFile(forReading: url, commonFormat: .pcmFormatFloat32, interleaved: false) else { throw Failure(code: "unreadable") }
        let rate = f.processingFormat.sampleRate
        if Double(f.length) / rate > maxSeconds { throw Failure(code: "too_long") }
        guard f.length > 0, let buf = AVAudioPCMBuffer(pcmFormat: f.processingFormat, frameCapacity: AVAudioFrameCount(f.length)) else { throw Failure(code: "empty") }
        do { try f.read(into: buf) } catch { throw Failure(code: "unreadable") }
        let ch = Int(buf.format.channelCount), n = Int(buf.frameLength)
        guard let data = buf.floatChannelData else { throw Failure(code: "unreadable") }
        var out = [Int16](repeating: 0, count: n)
        for i in 0..<n { var a: Float = 0; for c in 0..<ch { a += data[c][i] }; out[i] = Int16(max(-32768, min(32767, (a / Float(ch)) * 32767))) }
        return Pcm(samples: out, rate: Int(rate))
    }

    /// Mono 48 kHz s16le PCM -> raw Opus packets (+ timestamps in microseconds) at `bitrate`.
    static func encodeOpus(_ pcm: Data, bitrate: Int) -> (packets: [Data], stamps: [Int64])? {
        guard let inFmt = AVAudioFormat(commonFormat: .pcmFormatInt16, sampleRate: 48_000, channels: 1, interleaved: true) else { return nil }
        var desc = AudioStreamBasicDescription(mSampleRate: 48_000, mFormatID: kAudioFormatOpus, mFormatFlags: 0, mBytesPerPacket: 0, mFramesPerPacket: 960, mBytesPerFrame: 0, mChannelsPerFrame: 1, mBitsPerChannel: 0, mReserved: 0)
        guard let outFmt = AVAudioFormat(streamDescription: &desc), let conv = AVAudioConverter(from: inFmt, to: outFmt) else { return nil }
        conv.bitRate = bitrate
        let frames = pcm.count / 2
        guard let src = AVAudioPCMBuffer(pcmFormat: inFmt, frameCapacity: AVAudioFrameCount(frames)) else { return nil }
        src.frameLength = AVAudioFrameCount(frames)
        pcm.withUnsafeBytes { raw in if let p = raw.baseAddress { memcpy(src.int16ChannelData![0], p, pcm.count) } }
        var packets: [Data] = [], stamps: [Int64] = []
        var fed = false
        while true {
            let out = AVAudioCompressedBuffer(format: outFmt, packetCapacity: 16, maximumPacketSize: max(conv.maximumOutputPacketSize, 1500))
            var err: NSError?
            let status = conv.convert(to: out, error: &err) { _, st in
                if fed { st.pointee = .endOfStream; return nil }
                fed = true; st.pointee = .haveData; return src
            }
            if status == .error || err != nil { return nil }
            if let descs = out.packetDescriptions {
                for i in 0..<Int(out.packetCount) {
                    let d = descs[i]
                    packets.append(Data(bytes: out.data.advanced(by: Int(d.mStartOffset)), count: Int(d.mDataByteSize)))
                    stamps.append(Int64(packets.count - 1) * 20_000)
                }
            }
            if status == .endOfStream || status == .inputRanDry { break }
        }
        return packets.isEmpty ? nil : (packets, stamps)
    }

    static func toData(_ s: [Int16], _ from: Int = 0, _ to: Int? = nil) -> Data {
        let e = to ?? s.count
        return s[from..<e].withUnsafeBufferPointer { Data(buffer: $0) }
    }

    static func waveform(_ pcm: [Int16], buckets: Int) -> [Float] {
        var out = [Float](repeating: 0, count: buckets); let per = Double(pcm.count) / Double(buckets); var top: Float = 0
        for b in 0..<buckets {
            let from = Int(Double(b) * per), to = max(from + 1, Int(Double(b + 1) * per)); var m = 0
            for i in from..<min(to, pcm.count) { m = max(m, abs(Int(pcm[i]))) }
            out[b] = Float(m) / 32768; top = max(top, out[b])
        }
        if top > 0 { for i in 0..<buckets { out[i] /= top } }
        return out
    }

    /// Decode our / a peer's WebM via the OS (AVAudioFile opens Opus-in-WebM on recent iOS; nil when it cannot).
    static func decodeWebm(_ bytes: Data) -> Pcm? {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".webm")
        guard (try? bytes.write(to: url)) != nil else { return nil }
        defer { try? FileManager.default.removeItem(at: url) }
        return try? decode(url: url, maxSeconds: 3.0)   // security-3 L-4: the sender cap is 2.5 s, not 30
    }

    private static var engineHolder: [AVAudioPlayer] = []
    /// Play mono PCM through the call route at `volume`.
    static func play(_ pcm: [Int16], rate: Int, volume: Float) {
        var wav = Data()
        func le<T: FixedWidthInteger>(_ v: T) { var x = v.littleEndian; wav.append(Data(bytes: &x, count: MemoryLayout<T>.size)) }
        let dataLen = pcm.count * 2
        wav.append("RIFF".data(using: .ascii)!); le(UInt32(36 + dataLen)); wav.append("WAVEfmt ".data(using: .ascii)!); le(UInt32(16)); le(UInt16(1)); le(UInt16(1))
        le(UInt32(rate)); le(UInt32(rate * 2)); le(UInt16(2)); le(UInt16(16)); wav.append("data".data(using: .ascii)!); le(UInt32(dataLen))
        pcm.withUnsafeBufferPointer { wav.append(Data(buffer: $0)) }
        guard let p = try? AVAudioPlayer(data: wav) else { return }
        p.volume = volume; engineHolder.removeAll { !$0.isPlaying }; engineHolder.append(p); p.play()
    }
}
