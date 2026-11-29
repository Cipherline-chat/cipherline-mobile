import SwiftUI
import UniformTypeIdentifiers

// Twin of Android ui/CustomEntranceEditor.kt (desktop CustomEntranceSound.tsx): pick a file, choose up to 2.5 s on a waveform,
// preview, use. Levels / WebM / limits are the Rust core's; decode + Opus encode are EntranceAudio. iOS: written blind.
struct CustomEntranceSheet: View {
    let userId: String
    var onDone: (String) -> Void
    var onError: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var importing = false
    @State private var src: EntranceAudio.Pcm?
    @State private var name = ""
    @State private var peaks: [Float] = []
    @State private var start = 0.0
    @State private var len = 2.5
    @State private var msg = ""
    @State private var busy = false
    private let limits = entranceLimits()

    private func place(_ frac: CGFloat, _ seconds: Double) {
        start = min(max(0, seconds - len), max(0, Double(frac) * seconds - len / 2))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ClText(src == nil ? "Your own entrance sound" : name, Cl.Roles.bodyStrong)
            if let s = src {
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        HStack(spacing: 0) { ForEach(0..<peaks.count, id: \.self) { i in
                            let t = (Double(i) + 0.5) / Double(peaks.count) * s.seconds
                            Capsule().fill(t >= start && t <= start + len ? Cl.Colors.lume : Cl.Colors.faint.opacity(0.6)).frame(height: max(2, CGFloat(peaks[i]) * 64))
                                .frame(maxWidth: .infinity) } }
                    }
                    .frame(maxHeight: .infinity).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                    .contentShape(Rectangle())
                    // A tap or a sideways drag moves the window; a vertical swipe scrolls the sheet (HScrub).
                    .overlay(HScrub(onDrag: { p, _ in place(p.x / g.size.width, s.seconds) }, onTap: { p in place(p.x / g.size.width, s.seconds) }))
                }.frame(height: 72)
                Text("Start \(String(format: "%.1f", start)) s").font(.caption)
                ClSlider(value: start, onChange: { start = $0 }, min: 0, max: max(0.01, s.seconds - len), step: 0.01, enabled: !busy, label: "Start")
                Text("Length \(String(format: "%.2f", len)) s").font(.caption)
                ClSlider(value: len, onChange: { len = $0 }, min: limits[1], max: max(limits[1] + 0.01, min(limits[0], s.seconds)), step: 0.01, enabled: !busy, label: "Length")
                HStack {
                    ClButton("Preview", variant: .ghost, enabled: !busy) { Task { if let b = await build() { EntranceAudio.play(b.pcm, rate: b.rate, volume: Float(0.6 * b.gain)) } } }
                    ClButton("Use this sound", enabled: !busy) { Task { await use() } }
                }
                ClButton("Other file", variant: .ghost, size: .sm, enabled: !busy) { importing = true }
            } else {
                ClText("MP3, OGG, WAV, M4A or WebM, up to \(Int(limits[2] / 1_048_576)) MB. You choose up to \(limits[0]) seconds of it. It is processed and kept on your devices only.", Cl.Roles.caption, tone: .tertiary)
                ClButton("Choose a file") { importing = true }
            }
            if !msg.isEmpty { ClText(msg, Cl.Roles.caption, tone: .careful) }
        }
        .padding(20)
        .fileImporter(isPresented: $importing, allowedContentTypes: [UTType.audio] + (UTType(filenameExtension: "webm").map { [$0] } ?? [])) { r in
            guard case let .success(url) = r else { return }
            msg = ""
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).flatMap { $0 } ?? 1
            if let bad = entranceCheckInputFile(name: url.lastPathComponent, mime: UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? "", size: UInt64(max(1, size))) { msg = entranceErrorText(code: bad); return }
            busy = true
            Task.detached {
                do {
                    let pcm = try EntranceAudio.decode(url: url, maxSeconds: limits[3])
                    await MainActor.run { src = pcm; name = url.lastPathComponent; peaks = EntranceAudio.waveform(pcm.samples, buckets: 120); start = 0; len = min(limits[0], pcm.seconds); busy = false }
                } catch { await MainActor.run { msg = entranceErrorText(code: (error as? EntranceAudio.Failure)?.code ?? ""); busy = false } }
            }
        }
    }

    private struct Built { let webm: Data; let durationMs: Int64; let pcm: [Int16]; let rate: Int; let gain: Double }
    private func build() async -> Built? {
        guard let s = src else { return nil }
        busy = true; msg = ""; defer { busy = false }
        let from = Int(start * Double(s.rate)), to = min(s.samples.count, from + Int(len * Double(s.rate)))
        do {
            let clip = try entranceProcessClip(pcmS16le: EntranceAudio.toData(s.samples, from, to), sampleRate: UInt32(s.rate), startS: 0, lengthS: Double(to - from) / Double(s.rate))
            for br in entranceBitrates() {
                guard let enc = EntranceAudio.encodeOpus(clip.pcmS16le, bitrate: Int(br)) else { msg = entranceErrorText(code: "encode_failed"); return nil }
                let out = try entranceMuxWebm(packets: enc.packets, timestampsUs: enc.stamps, opusHead: nil, durationMs: Double(clip.durationMs))
                if out.count <= Int(limits[4]) {
                    let dec = EntranceAudio.decodeWebm(out)
                    return Built(webm: out, durationMs: clip.durationMs, pcm: dec?.samples ?? [], rate: dec?.rate ?? 48_000,
                                 gain: dec.map { entranceListenerGain(pcmS16le: EntranceAudio.toData($0.samples), channels: 1, sampleRate: UInt32($0.rate)) } ?? 1)
                }
            }
            msg = entranceErrorText(code: "too_large")
        } catch { msg = entranceErrorText(code: "\(error)".contains("silent") ? "silent" : "") }
        return nil
    }
    private func use() async {
        guard let b = await build() else { return }
        guard let id = try? Core.shared.engine.ownEntranceSoundSet(bytes: b.webm, durationMs: b.durationMs) else { msg = entranceErrorText(code: "encode_failed"); return }
        do { try await CallPersonalization.shared.saveOwn(userId, sound: .some("custom:\(id)")); onDone("Entrance sound: your custom sound, \(String(format: "%.1f", Double(b.durationMs) / 1000)) s") }
        catch { onError("Your sound is saved on this device, but it could not be turned on for calls. Check your connection and pick Custom again.") }
        dismiss()
    }
}
