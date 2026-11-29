import Combine
import AVFoundation
import AVKit
import ImageIO
import PDFKit
import PhotosUI
import SwiftUI
import UIKit
import UniformTypeIdentifiers

// Desktop renders attachments in two layers — ChatPane's wrapper states (A3 progress card with
// Cancel, A4 red failure card, A6 "Large file encrypted") around FileViewer.tsx's per-kind rows.
// This file is both, with desktop's measurements. Decrypted bytes stay in memory (desktop's object
// URLs) except a video: AVPlayer needs a file, so it gets a complete-protection temp file that is
// removed when the row goes away.

/// Decoded inline images, so scrolling back never re-decodes.
enum MediaMemory {
    static let images: NSCache<NSString, UIImage> = { let c = NSCache<NSString, UIImage>(); c.totalCostLimit = DeviceClass.cacheBytes(48 * 1024 * 1024); return c }()
}

/// perf-c: the on-disk thumbnails of inline pictures (core `media_thumb.rs`: encrypted under the picture's own file key, so nothing plaintext is ever
/// written). A re-open of a chat, or a cold start, reads ~50 KB per picture instead of decrypting + hashing the whole file. Everything here runs OFF the
/// main thread (it is a SQLite read plus a small file read); the main thread only ever sees the decoded `UIImage` in `MediaMemory`.
enum MediaThumbs {
    /// Longest side kept on disk: the 320 pt inline box at the screen's scale (the core rounds up to its 1024 bucket).
    static func px(scale: CGFloat) -> UInt32 { MediaBoxPlan.thumbPx(scale: scale) }

    /// Decode the stored thumbnail of `messageId`, if there is one. Nil = not stored (the caller takes the full path).
    nonisolated static func read(_ messageId: String, px: UInt32) async -> UIImage? {
        await Task.detached(priority: .userInitiated) { () -> UIImage? in
            guard let d = Core.shared.engine.mediaThumbGet(messageId: messageId, maxPx: px) else { return nil }
            return downsample(d, maxPixel: CGFloat(px))
        }.value
    }

    /// Keep a downsample made from the full picture for next time (never blocks the row).
    nonisolated static func store(_ img: UIImage, messageId: String, px: UInt32) {
        Task.detached(priority: .utility) {
            if let d = Avatars.thumbData(img) { _ = Core.shared.engine.mediaThumbPut(messageId: messageId, maxPx: px, bytes: d) }
        }
    }

    /// For the thread opening: decode these messages' thumbnails into `MediaMemory` ahead of their rows (rows then have the picture in their FIRST body).
    @MainActor static func warm(_ messageIds: [String], scale: CGFloat) {
        let want = messageIds.filter { MediaMemory.images.object(forKey: $0 as NSString) == nil }
        guard !want.isEmpty else { return }
        let p = px(scale: scale)
        Task.detached(priority: .userInitiated) {
            for id in want {
                guard let d = Core.shared.engine.mediaThumbGet(messageId: id, maxPx: p), let img = downsample(d, maxPixel: CGFloat(p)) else { continue }
                MediaMemory.images.setObject(img, forKey: id as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4))
            }
        }
    }
}

private enum Load: Equatable {
    case decrypting
    case progress(Float)
    case failed(String)
    case manual
    case ready(Data)
    /// An inline picture draws its (reserved) box in these two states.
    var isImageLoading: Bool { switch self { case .decrypting, .progress, .ready: return true; default: return false } }
    var fraction: Float? { if case let .progress(f) = self { return f }; return nil }
}

func formatBytes(_ n: Int64) -> String {
    switch n {
    case ..<1024: return "\(n) B"
    case ..<(1024 * 1024): return String(format: "%.1f KB", Double(n) / 1024)
    case ..<(1024 * 1024 * 1024): return String(format: "%.1f MB", Double(n) / 1_048_576)
    default: return String(format: "%.2f GB", Double(n) / 1_073_741_824)
    }
}

private func nunito(_ size: CGFloat, _ weight: String = "Regular", _ lh: CGFloat? = nil) -> Cl.TypeRole {
    Cl.TypeRole(postScriptName: "Nunito-\(weight)", size: size, lineHeight: lh ?? (size * 1.3).rounded(), tracking: 0)
}

private func downsample(_ data: Data, maxPixel: CGFloat) -> UIImage? {
    // Security I-05 (audit A5), written blind: read the declared size from the header first and refuse an absurd one, same limits as
    // Android's ImageGuard (16384 a side, 100 MP), before ImageIO is asked to build a thumbnail of it.
    guard let (w, h) = ImageGuard.dimensions(data), ImageGuard.acceptable(w, h) else { return nil }
    guard let src = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
    let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                                 kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: maxPixel]
    guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }
    return UIImage(cgImage: cg)
}

/// Fit inside 320 × 320 (desktop `maxWidth/maxHeight: 320px`), never upscaled.
private func fitBox(_ w: Int64?, _ h: Int64?, max m: CGFloat = 320) -> CGSize? { MediaBoxPlan.fit(w, h, max: m) }

private func reason(_ e: Error) -> String { let t = errorText(e); return t.isEmpty ? "Something went wrong decrypting this file." : t }

struct AttachmentBody: View {
    let m: MessageFfi
    let a: AttachmentFfi
    let onLongPress: () -> Void
    let onSave: () -> Void
    let onOpenImage: (UIImage) -> Void
    let onDiscard: () -> Void
    @ObservedObject private var core = Core.shared
    @State private var load: Load
    @State private var upload: Float = 0
    @State private var attempt = 0

    init(m: MessageFfi, a: AttachmentFfi, onLongPress: @escaping () -> Void, onSave: @escaping () -> Void, onOpenImage: @escaping (UIImage) -> Void, onDiscard: @escaping () -> Void) {
        self.m = m; self.a = a; self.onLongPress = onLongPress; self.onSave = onSave; self.onOpenImage = onOpenImage; self.onDiscard = onDiscard
        // A persisted failure is retried once on open; a failure now shows the red card with Retry.
        // A missing / zero / negative declared size is "unknown" and is gated like a large file (security P-06).
        let gated = a.byteSize <= 0 || a.byteSize > Core.shared.engine.autoDecryptLimit()
        _load = State(initialValue: gated && a.state != "uploading" ? .manual : .decrypting)
    }

    private var isInlineImage: Bool { if case .image = a.kind { return true }; return false }

    /// Office / CSV / text cards get their preview from the core; a generic row needs nothing.
    private var needsBytes: Bool {
        switch a.kind { case .image, .gif, .video, .audio, .pdf: return true; default: return false }
    }

    var body: some View {
        Group {
            if a.state == "uploading" {
                // Desktop shows the bar on the staged chip; the native client posts the row at once,
                // so the bar rides here in desktop's progress-card shape. Cancel discards it.
                ProgressCard(filename: a.filename, fraction: upload, onCancel: onDiscard)
            } else if isInlineImage, load.isImageLoading {
                // perf-c: ONE branch for the whole life of an inline picture, so the row keeps the size of the final picture from its first frame
                // (it was a "Decrypting…" row, then a progress card, then the picture: three sizes) and keeps its `@State` through progress updates.
                ImageAttachment(m: m, a: a, progress: load.fraction, attempt: attempt, onFail: { load = .failed($0) }, onCancel: { load = .manual }, onLongPress: onLongPress, onOpen: onOpenImage)
            } else {
                switch load {
                case let .failed(r): FailureCard(filename: a.filename, reason: r) { load = .decrypting; attempt += 1 }
                case .manual: ManualCard(filename: a.filename) { load = .decrypting; attempt += 1 }
                case let .progress(f): ProgressCard(filename: a.filename, fraction: f) { load = .manual }
                case .decrypting: if needsBytes { DecryptingRow(filename: a.filename) } else { kindBody(nil) }
                case let .ready(d): kindBody(d)
                }
            }
        }
        .onReceive(core.events) { e in
            guard case let .media(id, _, state, p) = e, id == m.id else { return }
            if state == "uploading" { upload = p }
            if state == "downloading", needsBytes, load == .decrypting || { if case .progress = load { return true }; return false }() { load = .progress(p) }
        }
        .task(id: "\(m.id)-\(attempt)-\(a.state)") {
            guard needsBytes, !isInlineImage, a.state != "uploading" else { return }   // an inline picture loads itself (thumbnail first), see ImageAttachment
            switch load { case .decrypting, .progress: break; default: return }
            // scroll-fix-2: while the feed is being flung through, a row has to stay on screen for a beat before it asks for its bytes (a row flung past
            // is cancelled by SwiftUI when it leaves, inside the sleep). At rest (opening a chat, an arrival, Retry) there is no wait. The core queues what
            // starts (few at once, newest first) and backs off a 429 (core media_gate.rs), so a fling never ends as a failure card.
            if FeedActivity.moving {
                try? await Task.sleep(nanoseconds: FeedActivity.dwellNanos)
                if Task.isCancelled { return }
            }
            do { load = .ready(try await core.engine.fetchMedia(messageId: m.id)) } catch { load = .failed(reason(error)) }
        }
    }

    @ViewBuilder private func kindBody(_ d: Data?) -> some View {
        switch a.kind {
        case .image: ImageAttachment(m: m, a: a, progress: nil, attempt: attempt, onFail: { load = .failed($0) }, onCancel: { load = .manual }, onLongPress: onLongPress, onOpen: onOpenImage)
        case .gif: GifAttachment(m: m, a: a, data: d ?? Data(), onLongPress: onLongPress, onOpen: onOpenImage)
        case .video: VideoAttachment(m: m, a: a, data: d ?? Data(), onLongPress: onLongPress, onSave: onSave)
        case .audio: AudioAttachment(m: m, a: a, data: d ?? Data(), onSave: onSave)
        case .pdf: PdfCard(a: a, data: d ?? Data(), onSave: onSave)
        case .excel: DocCard(m: m, a: a, badge: "Excel", color: Color(hex: 0x1D6F42), icon: .fileSpreadsheet, iconAlpha: 0.7, tinted: true, onSave: onSave)
        case .word: DocCard(m: m, a: a, badge: "Word", color: Color(hex: 0x2B5EB8), icon: .fileText, iconAlpha: 0.7, tinted: true, onSave: onSave)
        case .csv: DocCard(m: m, a: a, badge: a.filename.lowercased().hasSuffix(".tsv") ? "TSV" : "CSV", color: Color(hex: 0x27AE60), icon: .fileSpreadsheet, iconAlpha: 0.6, tinted: false, onSave: onSave)
        case let .text(lang): DocCard(m: m, a: a, badge: lang, color: Color(hex: 0x25E0C8), icon: .fileCode, iconAlpha: 0.6, tinted: false, mono: true, onSave: onSave)
        case .generic: GenericRow(a: a, note: nil, onSave: onSave)
        }
    }
}

extension Color {
    init(hex: UInt32) { self.init(red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255) }
}

// ── wrapper states ─────────────────────────────────────────────────────────────────────

private struct DecryptingRow: View {
    let filename: String
    @ClReduceMotion private var reduce
    @State private var spin = false
    var body: some View {
        HStack(spacing: 10) {
            ZStack {
                Circle().stroke(Cl.Colors.border, lineWidth: 2)
                Circle().trim(from: 0, to: 0.25).stroke(Cl.Colors.lume, lineWidth: 2).rotationEffect(.degrees(spin ? 360 : 0))
            }
            .frame(width: 16, height: 16)
            .clAmbientLoop($spin, .linear(duration: 1).repeatForever(autoreverses: false))   // a spinner: runs while visible only (Ambient.swift)
            ClText("Decrypting \(filename)…", nunito(14.4, "Regular", 19), color: Cl.Colors.text.opacity(0.7), lines: 1)
        }
        .padding(10)
        .background(Cl.Colors.bright.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))
    }
}

private struct ProgressCard: View {
    let filename: String
    let fraction: Float
    let onCancel: () -> Void
    @ClReduceMotion private var reduce
    @State private var pulse = false
    var body: some View {
        HStack(spacing: 12) {
            ClIconView(icon: .clock, size: 20, color: Cl.Colors.muted).opacity(pulse ? 0.5 : 1)
                .clAmbientLoop($pulse, .easeInOut(duration: 1).repeatForever())   // only while visible (Ambient.swift)
            VStack(alignment: .leading, spacing: 6) {
                ClText(filename, nunito(12, "Regular", 15), color: Cl.Colors.text.opacity(0.9), lines: 1)
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Cl.Colors.bright.opacity(0.10))
                        Rectangle().fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(min(max(fraction, 0), 1)))
                    }
                    .clipShape(Capsule())
                }
                .frame(height: 4)
            }
            .frame(minWidth: 160)
            ClButton(variant: .ghost, size: .sm, icon: .close, iconOnly: true, accessibilityLabel: "Cancel", action: onCancel)
        }
        .padding(12)
        .frame(minWidth: 260, alignment: .leading)
        .background(Cl.Colors.bright.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))
    }
}

private struct FailureCard: View {
    let filename: String
    let reason: String
    let onRetry: () -> Void
    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            ClIconView(icon: .warning, size: 14, color: Cl.Colors.flash)
                .frame(width: 28, height: 28)
                .background(Cl.Colors.flash.opacity(0.15), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Cl.Colors.flash.opacity(0.25), lineWidth: 1))
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                ClText("Couldn’t decrypt \(filename)", nunito(12, "SemiBold", 15), lines: 1)
                ClText(reason, nunito(11, "Regular", 15), color: Cl.Colors.flash.opacity(0.7))
                ClButton("Retry", variant: .ghost, size: .sm, icon: .refresh, action: onRetry).padding(.top, 8)
            }
        }
        .padding(14)
        .frame(minWidth: 260, maxWidth: 360, alignment: .leading)
        .background(Cl.Colors.flash.opacity(0.08), in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.flash.opacity(0.25), lineWidth: 1))
    }
}

private struct ManualCard: View {
    let filename: String
    let onDecrypt: () -> Void
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 12) {
                ClIconView(icon: .lock, size: 24, color: Cl.Colors.lume)
                VStack(alignment: .leading, spacing: 0) {
                    ClText(filename, nunito(13, "SemiBold", 17), lines: 1)
                    ClText("Large file encrypted", nunito(11, "Regular", 15), color: Cl.Colors.text.opacity(0.5))
                }
            }
            ClButton("Decrypt & View", size: .sm, fullWidth: true, action: onDecrypt)
        }
        .padding(16)
        .frame(maxWidth: 340, alignment: .leading)
        .background(Cl.Colors.bright.opacity(0.05), in: RoundedRectangle(cornerRadius: 12))
    }
}

// ── image / GIF ────────────────────────────────────────────────────────────────────────

private struct ImageAttachment: View {
    let m: MessageFfi
    let a: AttachmentFfi
    /// A real download in flight (the core's `downloading` events), 0...1.
    let progress: Float?
    let attempt: Int
    let onFail: (String) -> Void
    let onCancel: () -> Void
    let onLongPress: () -> Void
    let onOpen: (UIImage) -> Void
    @State private var image: UIImage?
    @State private var spin = false

    /// perf-c: the first body already has the picture when it is in memory (a thread that was warmed, a re-render, scrolling back).
    init(m: MessageFfi, a: AttachmentFfi, progress: Float?, attempt: Int, onFail: @escaping (String) -> Void, onCancel: @escaping () -> Void, onLongPress: @escaping () -> Void, onOpen: @escaping (UIImage) -> Void) {
        self.m = m; self.a = a; self.progress = progress; self.attempt = attempt; self.onFail = onFail; self.onCancel = onCancel; self.onLongPress = onLongPress; self.onOpen = onOpen
        _image = State(initialValue: MediaMemory.images.object(forKey: m.id as NSString))
    }

    var body: some View {
        // The box is reserved from the dimensions the core remembers (or the picture itself); an unmeasured picture reserves the same 240 x 180 it always did.
        let box = MediaBoxPlan.box(declaredW: a.width, declaredH: a.height, decodedW: image.map { Int64($0.size.width * $0.scale) }, decodedH: image.map { Int64($0.size.height * $0.scale) })
        ZStack {
            Cl.Colors.bright.opacity(0.04)
            if let image { Image(uiImage: image).resizable().scaledToFill() }   // no fade: it appears the frame it exists
            else { waiting(box) }
        }
        .overlay(alignment: .topTrailing) {
            if image == nil, progress != nil { ClButton(variant: .ghost, size: .sm, icon: .close, iconOnly: true, accessibilityLabel: "Cancel", action: onCancel).padding(4) }
        }
        .frame(width: box.width, height: box.height)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .contentShape(Rectangle())
        .onTapGesture { if let image { onOpen(image) } }
        .onLongPressGesture(minimumDuration: 0.34, perform: onLongPress)
        .accessibilityLabel("Image \(a.filename)").accessibilityAddTraits(.isImage)
        .task(id: "\(m.id)-\(attempt)") { await load() }
    }

    /// Spinner + the old "Decrypting …" wording inside the reserved box (nothing changes size); a download shows its bar and Cancel.
    @ViewBuilder private func waiting(_ box: CGSize) -> some View {
        VStack(spacing: 8) {
            if let p = progress {
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Cl.Colors.bright.opacity(0.10))
                        Rectangle().fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(min(max(p, 0), 1)))
                    }.clipShape(Capsule())
                }.frame(width: min(160, box.width - 32), height: 4)
            } else {
                ZStack {
                    Circle().stroke(Cl.Colors.border, lineWidth: 2)
                    Circle().trim(from: 0, to: 0.25).stroke(Cl.Colors.lume, lineWidth: 2).rotationEffect(.degrees(spin ? 360 : 0))
                }
                .frame(width: 16, height: 16)
                .clAmbientLoop($spin, .linear(duration: 1).repeatForever(autoreverses: false))
            }
            ClText("Decrypting \(a.filename)…", nunito(12, "Regular", 15), color: Cl.Colors.text.opacity(0.7), lines: 1).padding(.horizontal, 12)
        }
    }

    private func load() async {
        if image != nil { return }
        let scale = UIScreen.main.scale
        let p = MediaThumbs.px(scale: scale)
        // 1. The stored thumbnail (encrypted on disk; no full decrypt, no network, no main-thread read).
        if let img = await MediaThumbs.read(m.id, px: p), !Task.isCancelled {
            MediaMemory.images.setObject(img, forKey: m.id as NSString, cost: Int(img.size.width * img.scale * img.size.height * img.scale * 4))
            image = img
            return
        }
        if Task.isCancelled { return }
        // 2. First time: the whole file, once. scroll-fix-2: while the feed is being flung through, a row stays on screen for a beat before it asks
        // for its bytes. The core queues what starts (few at once, newest first) and backs off a 429 (core media_gate.rs).
        if FeedActivity.moving {
            try? await Task.sleep(nanoseconds: FeedActivity.dwellNanos)
            if Task.isCancelled { return }
        }
        do {
            let data = try await Core.shared.engine.fetchMedia(messageId: m.id)
            let maxPx = 320 * scale
            let img = await Task.detached { downsample(data, maxPixel: maxPx) }.value
            guard let img else { onFail("Something went wrong decrypting this file."); return }
            let px = (Int64(img.size.width * img.scale), Int64(img.size.height * img.scale))
            MediaMemory.images.setObject(img, forKey: m.id as NSString, cost: Int(px.0 * px.1 * 4))
            let needDims = a.width == nil, id = m.id
            Task.detached(priority: .utility) { if needDims { Core.shared.engine.setMediaDims(messageId: id, width: px.0, height: px.1) } }
            MediaThumbs.store(img, messageId: m.id, px: p)
            image = img
        } catch {
            if !Task.isCancelled { onFail(reason(error)) }
        }
    }
}

/// Animated GIF; under reduced motion it holds the first frame with a play badge (desktop GifPlayer).
/// gif-freeze: decoded OFF the main thread, bounded (`GifGuard` plan + `BoundedGif`: canvas, frame count, work, byte budget), and only when it is to
/// MOVE (Reduce Motion / "only when tapped" decode the first frame alone); at most `GifGuard.maxPlaying` GIFs move at once across the chat.
private struct GifAttachment: View {
    let m: MessageFfi
    let a: AttachmentFfi
    let data: Data
    let onLongPress: () -> Void
    let onOpen: (UIImage) -> Void
    @ClReduceMotion private var reduce
    @State private var animated: UIImage?
    @State private var still: UIImage?
    @State private var playing = false
    @State private var frozen = false
    @State private var decoded = false
    @State private var slot = false
    private let autoplay = autoplayGifs()
    private var wantMove: Bool { playing || (!reduce && autoplay) }

    var body: some View {
        // A GIF that gave no picture at all (over budget / undecodable) gets a placeholder the text fits in, whatever tiny size it declares.
        let box = (decoded && still == nil) ? CGSize(width: 200, height: 120)
            : (fitBox(a.width ?? still.map { Int64($0.size.width) }, a.height ?? still.map { Int64($0.size.height) }) ?? CGSize(width: 240, height: 180))
        ZStack {
            Cl.Colors.bright.opacity(0.04)
            if let animated, wantMove, slot { AnimatedImage(image: animated) }
            else if let still { Image(uiImage: still).resizable().scaledToFill(); PlayBadge() }
            else if decoded { ClText("Couldn’t show this GIF", Cl.Roles.caption, tone: .tertiary).multilineTextAlignment(.center).padding(8) }
        }
        .frame(width: box.width, height: box.height)
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(alignment: .bottomLeading) { if frozen || (wantMove && !slot && still != nil) { GifTag() } }
        .contentShape(Rectangle())
        .gifSlot(want: wantMove, force: playing, granted: $slot)
        .onTapGesture { if (reduce || !autoplay) && !playing { playing = true } else if let still { onOpen(still) } }
        .onLongPressGesture(minimumDuration: 0.34, perform: onLongPress)
        .accessibilityLabel("GIF \(a.filename)")
        .task(id: "\(m.id)#\(wantMove && slot)") {
            let animate = wantMove && slot
            let px = BoundedGif.maxPx(points: 320)
            let (r, dims, over) = await Task.detached(priority: .userInitiated) { () -> (GifDecoded, (Int, Int), Bool) in
                let v = GifGuard.plan(data)
                return (BoundedGif.decode(data, animate: animate, maxPx: px), (v.width, v.height), v.plan == .still || v.plan == .refuse)
            }.value
            if Task.isCancelled { return }
            animated = r.animated
            if let s = r.still { still = s }
            frozen = over
            decoded = true
            if a.width == nil, dims.0 > 0, r.still != nil { Core.shared.engine.setMediaDims(messageId: m.id, width: Int64(dims.0), height: Int64(dims.1)) }
        }
    }
}

struct AnimatedImage: UIViewRepresentable {
    let image: UIImage
    func makeUIView(context: Context) -> UIImageView {
        let v = UIImageView(image: image)
        v.contentMode = .scaleAspectFill; v.clipsToBounds = true
        v.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        v.setContentCompressionResistancePriority(.defaultLow, for: .vertical)
        return v
    }
    func updateUIView(_ v: UIImageView, context: Context) { v.image = image; v.startAnimating() }
}

private struct PlayBadge: View {
    var body: some View {
        ClIconView(icon: .play, size: 16, color: .white).frame(width: 36, height: 36).background(Color.black.opacity(0.45), in: Circle())
    }
}

/// Full-screen photo viewer (desktop ImageLightbox.tsx as a phone viewer — ux-polish #3, Android twin):
/// an OPAQUE black stage, the status bar and home indicator leave with the chrome on a tap, Close at
/// the leading edge, the name, then Save and Share (desktop's "Copy image"; the share sheet copies
/// too), pinch to zoom 1–6× with the pan clamped to the picture, double-tap zoom, swipe down at 1× to
/// close with the stage fading as it goes. A tap beside the picture closes (desktop).
struct ImageLightbox: View {
    let preview: UIImage
    let messageId: String
    let filename: String
    let onClose: () -> Void
    let onSave: () -> Void
    @ClReduceMotion private var reduce
    @State private var image: UIImage?
    @State private var scale: CGFloat = 1
    @State private var base: CGFloat = 1
    @State private var pan: CGSize = .zero
    @State private var panBase: CGSize = .zero
    @State private var drag: CGFloat = 0
    @State private var chrome = true
    @State private var shown = false

    var body: some View {
        let img = image ?? preview
        GeometryReader { geo in
            let w = geo.size.width, h = geo.size.height
            let a = img.size.width / max(img.size.height, 1)
            let fit = w / max(h, 1) > a ? CGSize(width: h * a, height: h) : CGSize(width: w, height: w / max(a, 0.01))
            let progress = min(1, abs(drag) / max(h / 3, 1))
            ZStack(alignment: .top) {
                Color.black.opacity(1 - 0.7 * progress).ignoresSafeArea().onTapGesture(perform: onClose)
                Image(uiImage: img).resizable().scaledToFit()
                    .frame(width: fit.width, height: fit.height)
                    .scaleEffect(scale * (shown ? 1 : 0.92) * (1 - 0.15 * progress))
                    .offset(x: pan.width, y: pan.height + drag)
                    .opacity(shown ? 1 : 0)
                    .frame(width: w, height: h)
                    .accessibilityLabel(filename)
                    .onTapGesture(count: 2) {
                        withAnimation(reduce ? nil : .spring(response: 0.3, dampingFraction: 0.8)) {
                            if scale > 1 { scale = 1; base = 1; pan = .zero; panBase = .zero } else { scale = 2.5; base = 2.5 }
                        }
                    }
                    .onTapGesture { withAnimation(reduce ? nil : .easeOut(duration: 0.15)) { chrome.toggle() } }
                    .gesture(MagnificationGesture()
                        .onChanged { scale = max(1, min(6, base * $0)); pan = Self.clamp(pan, scale, fit: fit, w: w, h: h) }
                        .onEnded { _ in base = scale; panBase = pan; if scale == 1 { pan = .zero; panBase = .zero } })
                    .simultaneousGesture(DragGesture(minimumDistance: 10)
                        .onChanged { v in
                            if scale > 1 { pan = Self.clamp(CGSize(width: panBase.width + v.translation.width, height: panBase.height + v.translation.height), scale, fit: fit, w: w, h: h) }
                            else { drag = v.translation.height }
                        }
                        .onEnded { _ in
                            panBase = pan
                            if scale <= 1 {
                                if abs(drag) > h / 6 { onClose() } else { withAnimation(reduce ? nil : .easeOut(duration: 0.2)) { drag = 0 } }
                            }
                        })
                if chrome {
                    HStack(spacing: 4) {
                        ClButton(variant: .ghost, icon: .close, iconOnly: true, accessibilityLabel: "Close", action: onClose)
                        ClText(filename, Cl.Roles.rowTitle, color: .white, lines: 1).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 4)
                        ClButton(variant: .ghost, icon: .download, iconOnly: true, accessibilityLabel: "Save image", action: onSave)
                        ShareLink(item: Image(uiImage: img), preview: SharePreview(filename, image: Image(uiImage: img))) {
                            ClIconView(icon: .share, size: 18, color: .white).frame(width: 44, height: 44)
                        }
                        .accessibilityLabel("Share image")
                    }
                    .padding(.horizontal, 8).padding(.top, 4).padding(.bottom, 16)
                    .background(LinearGradient(colors: [Color.black.opacity(0.7), .clear], startPoint: .top, endPoint: .bottom).ignoresSafeArea(edges: .top))
                    .opacity(1 - progress)
                    .transition(.opacity)
                }
            }
        }
        .statusBarHidden(!chrome)
        .persistentSystemOverlays(chrome ? .automatic : .hidden)
        .onAppear { withAnimation(reduce ? nil : .spring(response: 0.24, dampingFraction: 0.6)) { shown = true } }
        .task {
            guard let d = try? await Core.shared.engine.fetchMedia(messageId: messageId) else { return }
            image = await Task.detached { downsample(d, maxPixel: 4096) }.value
        }
    }
    /// Keeps the zoomed picture covering the stage: the pan never shows past its edges.
    private static func clamp(_ p: CGSize, _ s: CGFloat, fit: CGSize, w: CGFloat, h: CGFloat) -> CGSize {
        let mx = max(0, (fit.width * s - w) / 2), my = max(0, (fit.height * s - h) / 2)
        return CGSize(width: min(mx, max(-mx, p.width)), height: min(my, max(-my, p.height)))
    }
}

// ── video / audio ──────────────────────────────────────────────────────────────────────

/// A protected temp copy for AVFoundation (it cannot read from memory); removed with the row.
private final class TempMedia {
    let url: URL
    init?(data: Data, name: String) {
        let ext = (name as NSString).pathExtension
        url = FileManager.default.temporaryDirectory.appendingPathComponent("play-\(UUID().uuidString)").appendingPathExtension(ext.isEmpty ? "mp4" : ext)
        do { try data.write(to: url, options: [.completeFileProtection]) } catch { return nil }
    }
    deinit { try? FileManager.default.removeItem(at: url) }
}

private struct VideoAttachment: View {
    let m: MessageFfi
    let a: AttachmentFfi
    let data: Data
    let onLongPress: () -> Void
    let onSave: () -> Void
    @State private var file: TempMedia?
    @State private var poster: UIImage?
    @State private var player: AVPlayer?
    @State private var unplayable = false
    @State private var failed = false
    @State private var fullscreen = false
    @State private var duration: Double = 0
    @StateObject private var clockObs = VideoClock()
    @State private var fill = false
    @State private var flash: String?
    @State private var muted = false

    // media lane (Android twin) — a custom layer over AVPlayer instead of the stock VideoPlayer (which swallowed taps):
    // tap = play / pause inline (sheets-avatars, owner 2026-11-20: "doesn't allow you to pause and play it unless you're in full
    // screen" — a tap while playing used to open fullscreen and the bar hid itself 2.5 s into playback, so there was nothing left to
    // pause with); ended = replay; fullscreen = the bar's expand button (same player, same position) or the accessibility action;
    // double-tap left / right = -/+10 s (middle = play/pause); pinch = fill / fit; the inline bar (play / pause, scrubber, time, mute,
    // full screen) is always shown once playback started, like Android's InlineBar; a centre play badge while paused; a duration
    // badge before the first play; a retry card when playback fails.
    var body: some View {
        if unplayable && player == nil {
            GenericRow(a: a, note: "Can’t play this format here — download to watch", onSave: onSave)
        } else {
            let w = Double(a.width ?? poster.map { Int64($0.size.width) } ?? 16), h = Double(a.height ?? poster.map { Int64($0.size.height) } ?? 9)
            let ratio = CGFloat(w / max(h, 1))
            GeometryReader { g in
                ZStack {
                    // sheets-avatars item C: the tap / double-tap / pinch gestures live on the PICTURE layer only. They used to sit on
                    // the whole ZStack, so they also covered the inline bar and took its taps (Mute paused the video instead).
                    ZStack {
                        Color.black
                        if let player, !fullscreen { PlayerLayerView(player: player, fill: fill) }
                        if player == nil || fullscreen { if let poster { Image(uiImage: poster).resizable().aspectRatio(contentMode: fill ? .fill : .fit) } }
                    }
                    .frame(width: g.size.width, height: g.size.height)
                    .contentShape(Rectangle())
                    .gesture(SpatialTapGesture(count: 2).onEnded { v in doubleTap(v.location.x / max(g.size.width, 1)) }
                        .exclusively(before: SpatialTapGesture(count: 1).onEnded { _ in tap() }))
                    .simultaneousGesture(MagnificationGesture().onEnded { k in if k > 1.15 { fill = true } else if k < 0.87 { fill = false } })
                    if player == nil && !failed {
                        PlayBadge().allowsHitTesting(false)
                        if duration > 0 { VStack { Spacer(); HStack { Spacer(); ClText(clock(duration), Cl.Roles.monoSm, color: .white).padding(.horizontal, 6).padding(.vertical, 2).background(.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 6)) } }.padding(8).allowsHitTesting(false) }
                    }
                    if failed {
                        VStack(spacing: 8) {
                            ClText("Couldn’t play this video", Cl.Roles.bodyStrong, color: .white)
                            HStack(spacing: 8) { ClButton("Retry", size: .sm) { retry() }; ClButton("Save", variant: .ghost, size: .sm, action: onSave) }
                        }.padding(14).background(Cl.Colors.deep.opacity(0.92), in: RoundedRectangle(cornerRadius: 14))
                    }
                    if let f = flash { ClText(f, Cl.Roles.label, color: .white).padding(.horizontal, 12).padding(.vertical, 6).background(.black.opacity(0.55), in: Capsule()).allowsHitTesting(false) }
                    if player != nil && !fullscreen && !failed && !clockObs.playing { PlayBadge().allowsHitTesting(false) }
                    if player != nil && !fullscreen && !failed { bar }
                }
            }
            .fullScreenCover(isPresented: $fullscreen) { if let player { FullscreenVideo(player: player) { fullscreen = false } } }
            .aspectRatio(ratio, contentMode: .fit)
            .frame(maxWidth: min(400, 320 * ratio), maxHeight: 320)
            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
            .onLongPressGesture(minimumDuration: 0.34, perform: onLongPress)
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Video \(a.filename)")
            .accessibilityAction(named: "Full screen") { if player == nil { start() }; fullscreen = true }
            .onDisappear { player?.pause() }
            .task(id: m.id) {
                guard file == nil, let f = TempMedia(data: data, name: a.filename) else { if file == nil { unplayable = true }; return }
                file = f
                let asset = AVURLAsset(url: f.url)
                let gen = AVAssetImageGenerator(asset: asset)
                gen.appliesPreferredTrackTransform = true
                if let cg = try? gen.copyCGImage(at: .zero, actualTime: nil) {
                    poster = UIImage(cgImage: cg)
                    if a.width == nil { Core.shared.engine.setMediaDims(messageId: m.id, width: Int64(cg.width), height: Int64(cg.height)) }
                } else { unplayable = true }
                if let d = try? await asset.load(.duration), d.isNumeric { duration = d.seconds }
            }
        }
    }

    private var bar: some View {
        VStack { Spacer()
            HStack(spacing: 8) {
                Button { toggle() } label: { Image(systemName: clockObs.playing ? "pause.fill" : "play.fill").font(.system(size: 14, weight: .bold)).foregroundStyle(.white).frame(width: 32, height: 32) }
                    .accessibilityLabel(clockObs.playing ? "Pause" : "Play")
                ClSlider(value: clockObs.time, onChange: { v in player?.seek(to: CMTime(seconds: v, preferredTimescale: 600))}, min: 0, max: max(clockObs.duration > 0 ? clockObs.duration : duration, 0.1), step: 0.1, label: "Position")
                ClText("\(clock(clockObs.time)) / \(clock(clockObs.duration > 0 ? clockObs.duration : duration))", Cl.Roles.monoSm, color: .white).fixedSize()
                Button { muted.toggle(); player?.isMuted = muted } label: { Image(systemName: muted ? "speaker.slash.fill" : "speaker.wave.2.fill").font(.system(size: 13)).foregroundStyle(.white).frame(width: 30, height: 32) }
                    .accessibilityLabel(muted ? "Unmute" : "Mute")
                Button { fullscreen = true } label: { Image(systemName: "arrow.up.left.and.arrow.down.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(.white).frame(width: 30, height: 32) }
                    .accessibilityLabel("Full screen")
            }
            .padding(.horizontal, 8).padding(.vertical, 2)
            .background(LinearGradient(colors: [.clear, .black.opacity(0.65)], startPoint: .top, endPoint: .bottom))
        }
    }

    private func start() {
        guard player == nil, let file else { return }
        let p = AVPlayer(url: file.url)
        p.isMuted = muted
        player = p
        clockObs.attach(p) { failed = true; player = nil }
        VideoFocus.shared.playing(p)
        p.play()
    }
    private func retry() { failed = false; player = nil; start() }
    private func toggle() {
        guard let p = player else { start(); return }
        if clockObs.ended { p.seek(to: .zero); VideoFocus.shared.playing(p); p.play() } else if clockObs.playing { p.pause() } else { VideoFocus.shared.playing(p); p.play() }
    }
    private func tap() {
        guard let p = player else { start(); return }
        if clockObs.ended { p.seek(to: .zero); VideoFocus.shared.playing(p); p.play() }
        else if clockObs.playing { p.pause() }              // sheets-avatars: tap while playing = pause (was: fullscreen)
        else { VideoFocus.shared.playing(p); p.play() }
    }
    private func doubleTap(_ x: CGFloat) {
        guard let p = player else { start(); return }
        if x < 0.33 || x > 0.67 {
            let d: Double = x < 0.33 ? -10 : 10
            let t = max(0, p.currentTime().seconds + d)
            p.seek(to: CMTime(seconds: t, preferredTimescale: 600))
            UISelectionFeedbackGenerator().selectionChanged()
            flash = d < 0 ? "−10 s" : "+10 s"
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.7) { flash = nil }
        } else { toggle() }
    }
}

/// media-2 guarantees: ONE video plays at a time (starting another pauses the previous one), and a call (ringing or
/// joining) pauses whatever is playing.
final class VideoFocus {
    static let shared = VideoFocus()
    private weak var current: AVPlayer?
    func playing(_ p: AVPlayer) { if let c = current, c !== p { c.pause() }; current = p }
    func pauseAll() { current?.pause() }
    /// ios-calls-3 #7: a video is playing in the app right now (presence is never idle then).
    var isPlaying: Bool { (current?.rate ?? 0) > 0 }
}

/// Playback clock for the inline video (time, duration, playing, ended, failure).
final class VideoClock: ObservableObject {
    @Published var time: Double = 0
    @Published var duration: Double = 0
    @Published var playing = false
    @Published var ended = false
    private var obs: Any?
    private weak var player: AVPlayer?
    private var kvo: [NSKeyValueObservation] = []
    private var endObs: NSObjectProtocol?
    private var session: PlayerSessionTracker?   // silent-switch fix: .playback while this plays with sound (also covers the fullscreen sheet: same player)
    func attach(_ p: AVPlayer, onFail: @escaping () -> Void) {
        player = p
        session = PlayerSessionTracker(p)
        obs = p.addPeriodicTimeObserver(forInterval: CMTime(seconds: 0.25, preferredTimescale: 600), queue: .main) { [weak self] t in
            self?.time = t.seconds
            if let d = p.currentItem?.duration, d.isNumeric { self?.duration = d.seconds }
        }
        kvo = [
            p.observe(\.timeControlStatus, options: [.initial, .new]) { [weak self] pl, _ in DispatchQueue.main.async { self?.playing = pl.timeControlStatus != .paused; if self?.playing == true { self?.ended = false } } },
            p.observe(\.currentItem?.status, options: [.new]) { pl, _ in if pl.currentItem?.status == .failed { DispatchQueue.main.async { onFail() } } },
        ]
        endObs = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: p.currentItem, queue: .main) { [weak self] _ in self?.ended = true; self?.playing = false }
    }
    deinit { if let obs, let player { player.removeTimeObserver(obs) }; if let endObs { NotificationCenter.default.removeObserver(endObs) } }
}

/// AVPlayerLayer in a UIView (fit / fill), no system chrome — so our gestures receive every tap.
private struct PlayerLayerView: UIViewRepresentable {
    let player: AVPlayer
    let fill: Bool
    final class V: UIView { override class var layerClass: AnyClass { AVPlayerLayer.self }; var pl: AVPlayerLayer { layer as! AVPlayerLayer } }
    func makeUIView(context: Context) -> V { let v = V(); v.isUserInteractionEnabled = false; v.pl.player = player; v.pl.videoGravity = fill ? .resizeAspectFill : .resizeAspect; return v }
    func updateUIView(_ v: V, context: Context) { if v.pl.player !== player { v.pl.player = player }; v.pl.videoGravity = fill ? .resizeAspectFill : .resizeAspect }
}

/// Fullscreen video: the system player chrome (scrubber, speed, 10 s skip, AirPlay, PiP) around the SAME AVPlayer
/// the inline tile uses, so it continues from the same position. Swipe down or X closes; audio plays in .moviePlayback.
private struct FullscreenVideo: View {
    let player: AVPlayer
    let onClose: () -> Void
    @State private var drag: CGFloat = 0
    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.black.ignoresSafeArea()
            // One close button: AVPlayerViewController's own (it reports through the delegate below); ours duplicated it.
            PlayerController(player: player, onClose: onClose).ignoresSafeArea().offset(y: drag)
        }
        .gesture(DragGesture(minimumDistance: 24).onChanged { drag = max(0, $0.translation.height) }.onEnded { if $0.translation.height > 140 { onClose() } else { withAnimation { drag = 0 } } })
        .onAppear {
            UIApplication.shared.isIdleTimerDisabled = true
        }
        .onDisappear { UIApplication.shared.isIdleTimerDisabled = false }
        .statusBarHidden(true)
    }
}

private struct PlayerController: UIViewControllerRepresentable {
    let player: AVPlayer
    var onClose: () -> Void = {}
    final class Coord: NSObject, AVPlayerViewControllerDelegate {
        var onClose: () -> Void = {}
        func playerViewController(_ c: AVPlayerViewController, willEndFullScreenPresentationWithAnimationCoordinator coordinator: UIViewControllerTransitionCoordinator) { DispatchQueue.main.async { self.onClose() } }
    }
    func makeCoordinator() -> Coord { Coord() }
    func makeUIViewController(context: Context) -> AVPlayerViewController {
        let c = AVPlayerViewController()
        c.player = player; c.allowsPictureInPicturePlayback = true; c.showsPlaybackControls = true
        context.coordinator.onClose = onClose; c.delegate = context.coordinator
        return c
    }
    func updateUIViewController(_ c: AVPlayerViewController, context: Context) { if c.player !== player { c.player = player } }
}

private func clock(_ t: TimeInterval) -> String { let s = max(0, Int(t)); return String(format: "%d:%02d", s / 60, s % 60) }

/// A compact player ≤ 300 wide (desktop `<audio controls>`): play/pause, scrubber, elapsed / total.
private struct AudioAttachment: View {
    let m: MessageFfi
    let a: AttachmentFfi
    let data: Data
    let onSave: () -> Void
    @State private var player: AVAudioPlayer?
    @State private var playing = false
    @State private var pos: TimeInterval = 0
    @State private var failed = false
    @State private var sessionToken = SessionToken()
    private func seek(_ frac: CGFloat, _ dur: TimeInterval) {
        guard let p = player, dur > 0 else { return }
        p.currentTime = max(0, min(dur, dur * Double(frac))); pos = p.currentTime
    }

    var body: some View {
        if failed {
            GenericRow(a: a, note: "Can’t play this format here — download to watch", onSave: onSave)
        } else {
            let dur = player?.duration ?? 0
            HStack(spacing: 10) {
                Button {
                    guard let p = player else { return }
                    if p.isPlaying { p.pause() } else { p.play() }
                    playing = p.isPlaying
                } label: {
                    ClIconView(icon: playing ? .pause : .play, size: 16, color: Cl.Colors.onLume).frame(width: 32, height: 32).background(Cl.Colors.lume, in: Circle())
                }
                .accessibilityLabel(playing ? "Pause" : "Play")
                GeometryReader { g in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Cl.Colors.bright.opacity(0.12)).frame(height: 4)
                        Capsule().fill(Cl.Colors.lume).frame(width: dur > 0 ? g.size.width * CGFloat(pos / dur) : 0, height: 4)
                    }
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                    // This bar sits in the chat feed: a vertical swipe that starts on it must scroll the feed (it used to be swallowed), so
                    // the touches are a UIKit overlay that fails on a vertical start (HScrub). A tap seeks; so does a sideways drag.
                    .overlay(HScrub(onDrag: { p, _ in seek(p.x / g.size.width, dur) }, onTap: { p in seek(p.x / g.size.width, dur) }))
                }
                .frame(height: 24)
                ClText("\(clock(pos)) / \(clock(dur))", Cl.Roles.monoSm, tone: .secondary).padding(.trailing, 8).fixedSize()
            }
            .padding(6)
            .frame(maxWidth: 300)
            .background(Cl.Colors.bright.opacity(0.05), in: Capsule())
            .padding(.top, 4)
            // Battery: the 4 Hz position clock exists only while this note is playing (it was a Timer.publish on EVERY voice note in view).
            .task(id: playing) {
                while playing, !Task.isCancelled {
                    try? await Task.sleep(nanoseconds: 250_000_000)
                    guard let p = player else { continue }
                    pos = p.currentTime
                    if playing && !p.isPlaying { playing = false; if p.currentTime < 0.05 { pos = 0 } }
                }
            }
            .task(id: m.id) {
                if player == nil { if let p = try? AVAudioPlayer(data: data) { p.prepareToPlay(); player = p } else { failed = true } }
            }
            .onDisappear { player?.pause(); playing = false }
            .onChange(of: playing) { on in if on { MediaAudioSession.shared.begin(sessionToken, video: false) } else { MediaAudioSession.shared.end(sessionToken) } }
            .onDisappear { MediaAudioSession.shared.end(sessionToken) }
        }
    }
}

// ── cards (FileViewer.tsx cardBase / cardHeader / cardFooter) ──────────────────────────

private struct Card<Header: View, Body: View>: View {
    var maxWidth: CGFloat = 340
    let onSave: () -> Void
    @ViewBuilder let header: () -> Header
    @ViewBuilder let content: () -> Body
    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) { header() }
                .padding(.horizontal, 12).padding(.vertical, 9)
                .background(Cl.Colors.bright.opacity(0.03))
            Rectangle().fill(Cl.Colors.border).frame(height: 1)
            content()
            Rectangle().fill(Cl.Colors.bright.opacity(0.05)).frame(height: 1)
            HStack { Spacer(); DownloadLink(onSave: onSave) }
                .padding(.horizontal, 10).padding(.vertical, 7)
                .background(Cl.Colors.bright.opacity(0.02))
        }
        .frame(maxWidth: maxWidth)
        .background(ClTheme.palette.isLight ? Cl.Colors.deep : Color.black.opacity(0.35))   // light themes: a white card on the page (black .35 read as a grey slab)
        .clipShape(RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(Cl.Colors.border, lineWidth: 1))
    }
}

private struct CardTitle: View {
    let filename: String
    var body: some View { ClText(filename, nunito(12.8, "Regular", 16), color: Cl.Colors.text.opacity(0.85), lines: 1).frame(maxWidth: .infinity, alignment: .leading) }
}

private struct Badge: View {
    let text: String
    let color: Color
    var body: some View {
        ClText(text, Cl.TypeRole(postScriptName: "Nunito-SemiBold", size: 10.9, lineHeight: 14, tracking: 0.33), color: color)
            .padding(.horizontal, 6).padding(.vertical, 2)
            .background(color.opacity(0x22 / 255), in: RoundedRectangle(cornerRadius: 4))
            .fixedSize()
    }
}

private struct DownloadLink: View {
    let onSave: () -> Void
    var body: some View {
        Button(action: onSave) {
            HStack(spacing: 5) {
                ClIconView(icon: .download, size: 12, color: Cl.Colors.muted)
                ClText("Download", nunito(11.5, "Regular", 14), color: Cl.Colors.muted)
            }
            .padding(.horizontal, 8).padding(.vertical, 6)
        }
        .accessibilityLabel("Download")
    }
}

/// The red document glyph desktop draws for a PDF (rect, folded corner, "PDF").
private struct PdfGlyph: View {
    var body: some View {
        Canvas { ctx, size in
            let u = size.width / 24, red = Color(hex: 0xE74C3C)
            ctx.stroke(Path(roundedRect: CGRect(x: 3 * u, y: u, width: 14 * u, height: 18 * u), cornerRadius: 2 * u), with: .color(red), lineWidth: 1.5 * u)
            var corner = Path(); corner.move(to: CGPoint(x: 17 * u, y: u)); corner.addLine(to: CGPoint(x: 21 * u, y: 5 * u)); corner.addLine(to: CGPoint(x: 17 * u, y: 5 * u)); corner.closeSubpath()
            ctx.fill(corner, with: .color(red))
            ctx.draw(Text("PDF").font(.system(size: 5.5 * u, weight: .bold)).foregroundColor(red), at: CGPoint(x: 10 * u, y: 12.5 * u))
        }
        .frame(width: 14, height: 14)
    }
}

/// PDF: card ≤ 420 wide with the document inline in a 340-high scroller, then Download.
private struct PdfCard: View {
    let a: AttachmentFfi
    let data: Data
    let onSave: () -> Void
    /// Desktop documentPreview.ts AUTO_PREVIEW_MAX_BYTES.
    private static let autoPreviewMaxBytes = 5 * 1024 * 1024
    @State private var forced = false
    var body: some View {
        Card(maxWidth: 420, onSave: onSave) {
            PdfGlyph(); CardTitle(filename: a.filename); Badge(text: "PDF", color: Color(hex: 0xE74C3C))
        } content: {
            // Owner 2026-11-13: previews are automatic, no "Preview PDF" click. Only a large PDF
            // waits for a tap, with desktop's large-document rule and wording.
            if forced || data.count <= Self.autoPreviewMaxBytes { PdfInline(data: data).frame(height: 340) }
            else {
                VStack(spacing: 8) {
                    ClText("Large file — not previewed automatically.", Cl.Roles.caption, tone: .secondary)
                    ClButton("Preview anyway", variant: .ghost, size: .sm) { forced = true }
                }
                .frame(maxWidth: .infinity).padding(.vertical, 14)
            }
        }
    }
}

private struct PdfInline: UIViewRepresentable {
    let data: Data
    func makeUIView(context: Context) -> PDFView {
        let v = PDFView()
        v.autoScales = true; v.displayMode = .singlePageContinuous; v.displayDirection = .vertical
        v.backgroundColor = UIColor(white: 1, alpha: 0.02)
        v.document = PDFDocument(data: data)
        return v
    }
    func updateUIView(_ v: PDFView, context: Context) {}
}

private let previewNote = Cl.TypeRole(postScriptName: "Nunito-Regular", size: 12.5, lineHeight: 16, tracking: 0)

/// Excel / Word / CSV / text cards: the core builds the preview with desktop's limits and gates.
private struct DocCard: View {
    let m: MessageFfi
    let a: AttachmentFfi
    let badge: String
    let color: Color
    let icon: ClIcon
    let iconAlpha: Double
    let tinted: Bool
    var mono = false
    let onSave: () -> Void
    @State private var preview: PreviewFfi?
    @State private var error: String?
    @State private var sheet: UInt32 = 0
    @State private var force = false

    private var isExcel: Bool { if case .excel = a.kind { return true }; return false }
    private var isWord: Bool { if case .word = a.kind { return true }; return false }

    var body: some View {
        Card(onSave: onSave) {
            ClIconView(icon: icon, size: 14, color: (tinted ? color : Cl.Colors.text).opacity(iconAlpha))
            CardTitle(filename: a.filename)
            Badge(text: badge, color: color)
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                if case let .table(_, _, _, _, names)? = preview, names.count > 1 {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 2) {
                            ForEach(Array(names.enumerated()), id: \.offset) { i, name in
                                let on = UInt32(i) == sheet
                                ClText(name, Cl.TypeRole(postScriptName: on ? "Nunito-SemiBold" : "Nunito-Regular", size: 11.2, lineHeight: 14, tracking: 0), color: on ? Color(hex: 0x1D6F42) : Cl.Colors.muted, lines: 1)
                                    .padding(.horizontal, 10).padding(.vertical, 3)
                                    .background(on ? Color(hex: 0x1D6F42).opacity(0.25) : Cl.Colors.bright.opacity(0.05), in: UnevenRoundedRectangleCompat(top: 5))
                                    .onTapGesture { sheet = UInt32(i) }
                            }
                        }
                        .padding(.horizontal, 8).padding(.top, 6)
                    }
                }
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: "\(m.id)-\(sheet)-\(force)") {
            do { preview = try await Core.shared.engine.previewAttachment(messageId: m.id, sheet: sheet, force: force); error = nil } catch { self.error = reason(error) }
        }
    }

    @ViewBuilder private var content: some View {
        if let error {
            ClText(error, previewNote, color: Cl.Colors.flash).padding(.horizontal, 12).padding(.vertical, 14)
        } else if let preview {
            switch preview {
            case .needsConsent:
                VStack(alignment: .leading, spacing: 8) {
                    ClText("Large file — not previewed automatically.", previewNote, color: Cl.Colors.text.opacity(0.5))
                    ClButton("Preview anyway", variant: .ghost, size: .sm) { force = true }
                }
                .padding(.horizontal, 12).padding(.vertical, 14)
            case let .unavailable(r):
                ClText(r, previewNote, color: Cl.Colors.text.opacity(0.5)).padding(.horizontal, 12).padding(.vertical, 14)
            case let .table(rows, totalRows, totalCols, partial, names):
                if rows.isEmpty {
                    ClText(isExcel ? "(empty sheet)" : "(empty file)", previewNote, color: Cl.Colors.text.opacity(0.3)).italic().padding(.horizontal, 12).padding(.vertical, 14)
                } else {
                    SheetTable(rows: rows, totalRows: Int(totalRows), totalCols: Int(totalCols))
                    let plus = partial ? "+" : ""
                    let meta = "\(totalRows)\(plus) row\(totalRows != 1 ? "s" : "") · \(totalCols) col\(totalCols != 1 ? "s" : "")" + (names.count > 1 ? " · \(names.count) sheets" : "")
                    ClText(meta, nunito(10.7, "Regular", 14), color: Cl.Colors.text.opacity(0.3)).padding(.horizontal, 12).padding(.top, 4).padding(.bottom, 6)
                }
            case let .text(text, cut, empty):
                let role = Cl.TypeRole(postScriptName: mono ? "JetBrainsMono-Regular" : "Nunito-Regular", size: 12, lineHeight: 19.2, tracking: 0)
                VStack(alignment: .leading, spacing: 4) {
                    if empty { ClText(isWord ? "(empty document)" : "(empty file)", role, color: Cl.Colors.text.opacity(0.3)).italic() }
                    else { ClText(text, role, color: Cl.Colors.text.opacity(0.85)) }
                    if cut { ClText("…", role, color: Cl.Colors.text.opacity(0.3)) }
                }
                .padding(.horizontal, 12).padding(.vertical, 10)
            }
        } else {
            ClText(isExcel ? "Loading…" : "Loading preview…", previewNote, color: Cl.Colors.text.opacity(0.5)).padding(.horizontal, 12).padding(.vertical, 14)
        }
    }
}

/// Top-corners-only rounding that also works on iOS 16 (UnevenRoundedRectangle is 17+).
private struct UnevenRoundedRectangleCompat: Shape {
    let top: CGFloat
    func path(in r: CGRect) -> Path {
        Path(UIBezierPath(roundedRect: r, byRoundingCorners: [.topLeft, .topRight], cornerRadii: CGSize(width: top, height: top)).cgPath)
    }
}

/// Desktop SheetTable: fixed equal columns (≤ 7, then a 20 pt "…" column), header row bold, zebra.
private struct SheetTable: View {
    let rows: [[String]]
    let totalRows: Int
    let totalCols: Int
    var body: some View {
        let cols = max(1, min(totalCols, 7)), extra = totalCols > 7
        VStack(spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { ri, row in
                HStack(spacing: 0) {
                    ForEach(0..<cols, id: \.self) { ci in
                        ClText(ci < row.count ? row[ci] : "", Cl.TypeRole(postScriptName: ri == 0 ? "Nunito-SemiBold" : "Nunito-Regular", size: 11.5, lineHeight: 15, tracking: 0),
                               color: Cl.Colors.text.opacity(ri == 0 ? 0.85 : 0.65), lines: 1)
                            .padding(.horizontal, 8).padding(.vertical, 4)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    if extra { ClText("…", nunito(10.4), color: Cl.Colors.text.opacity(0.3)).frame(width: 20) }
                }
                .background(ri == 0 ? Cl.Colors.bright.opacity(0.05) : ri % 2 == 0 ? Cl.Colors.bright.opacity(0.015) : .clear)
                Rectangle().fill(Cl.Colors.bright.opacity(0.04)).frame(height: 1)
            }
            if totalRows > 6 {
                let more = totalRows - 6
                ClText("… \(more) more row\(more != 1 ? "s" : "")", nunito(10.9, "Regular", 14), color: Cl.Colors.text.opacity(0.3)).italic()
                    .padding(.horizontal, 8).padding(.vertical, 4).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// Generic row: file glyph, filename, MIME (or the playback note), 32 pt download button.
private struct GenericRow: View {
    let a: AttachmentFfi
    let note: String?
    let onSave: () -> Void
    var body: some View {
        HStack(spacing: 12) {
            ClIconView(icon: .fileText, size: 20, color: Cl.Colors.text.opacity(0.4))
            VStack(alignment: .leading, spacing: 0) {
                ClText(a.filename, nunito(15.2, "Regular", 20), lines: 1)
                ClText(note ?? (a.mime.isEmpty ? "application/octet-stream" : a.mime), nunito(12, "Regular", 16), color: Cl.Colors.text.opacity(0.5), lines: 2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: onSave) {
                ClIconView(icon: .download, size: 16, color: Cl.Colors.text.opacity(0.6)).frame(width: 32, height: 32).background(Cl.Colors.bright.opacity(0.06), in: RoundedRectangle(cornerRadius: 8))
            }
            .accessibilityLabel("Download \(a.filename)")
        }
        .padding(.horizontal, 14).padding(.vertical, 12)
        .frame(maxWidth: 400)
        .background(Cl.Colors.bright.opacity(0.04), in: RoundedRectangle(cornerRadius: 12))
    }
}

// ── composer: staged files (ChatPane.tsx 6115-6195) ────────────────────────────────────

struct StagedFile: Identifiable {
    let id = UUID()
    let url: URL        // a copy in the app's outgoing area; the core deletes it after upload
    let name: String
    let size: Int64
    let mime: String
    let thumb: UIImage?

    var isMedia: Bool { mime.hasPrefix("image/") || mime.hasPrefix("video/") }
}

enum Staging {
    static var outgoing: URL {
        let d = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("media/outgoing")
        try? FileManager.default.createDirectory(at: d, withIntermediateDirectories: true)
        return d
    }

    static func mime(for name: String) -> String {
        UTType(filenameExtension: (name as NSString).pathExtension)?.preferredMIMEType ?? "application/octet-stream"
    }

    static func thumb(_ url: URL, mime: String) -> UIImage? {
        if mime.hasPrefix("image/"), let d = try? Data(contentsOf: url) { return downsample(d, maxPixel: 300) }
        if mime.hasPrefix("video/") {
            let g = AVAssetImageGenerator(asset: AVURLAsset(url: url)); g.appliesPreferredTrackTransform = true
            return (try? g.copyCGImage(at: .zero, actualTime: nil)).map { UIImage(cgImage: $0) }
        }
        return nil
    }

    /// photo-orient + A9: bake the EXIF rotation into the pixels and strip the metadata (GPS, camera, time) of a staged picture / video, in place, off the main
    /// thread. The core finds the type from the file's BYTES (an extensionless JPEG is cleaned like any other) and cleans JPEG / PNG / WebP / GIF / video; HEIC / HEIF /
    /// AVIF / TIFF / RAW are re-rendered to a metadata-free JPEG (`MediaClean`). FAIL CLOSED: when that cannot be done the staged copy is deleted, `onRefuse` gets the
    /// message and nil comes back, so the file is never sent. Every staged file goes through here, whatever its declared MIME.
    static func prepared(_ f: StagedFile, onRefuse: @escaping (String) -> Void) async -> StagedFile? {
        let url = f.url, name = f.name, mime = f.mime
        let r: Result<MediaClean.Cleaned, MediaClean.Refused> = await Task.detached(priority: .userInitiated) {
            do { return .success(try MediaClean.clean(url: url, name: name, mime: mime, core: { try preparePhotoForSend(path: $0, mime: $1) })) }
            catch let e as MediaClean.Refused { return .failure(e) }
            catch { return .failure(MediaClean.Refused(message: MediaClean.refusal(name))) }
        }.value
        switch r {
        case .failure(let e): onRefuse(e.message); return nil
        case .success(let c):
            let n = ((try? FileManager.default.attributesOfItem(atPath: c.url.path))?[.size] as? NSNumber)?.int64Value ?? f.size
            let t = c.url == f.url ? f.thumb : (thumb(c.url, mime: c.mime) ?? f.thumb)
            return StagedFile(url: c.url, name: c.name, size: n, mime: c.mime, thumb: t)
        }
    }

    /// From the Files picker: copy out of the security-scoped URL.
    static func fromFile(_ src: URL) -> StagedFile? {
        let scoped = src.startAccessingSecurityScopedResource()
        defer { if scoped { src.stopAccessingSecurityScopedResource() } }
        let dst = outgoing.appendingPathComponent(UUID().uuidString)
        guard (try? FileManager.default.copyItem(at: src, to: dst)) != nil else { return nil }
        let name = src.lastPathComponent, mime = mime(for: name)
        let size = ((try? FileManager.default.attributesOfItem(atPath: dst.path))?[.size] as? NSNumber)?.int64Value ?? 0
        return StagedFile(url: dst, name: name, size: size, mime: mime, thumb: thumb(dst, mime: mime))
    }

    /// From the photo library.
    static func fromPhoto(_ item: PhotosPickerItem) async -> StagedFile? {
        guard let data = try? await item.loadTransferable(type: Data.self) else { return nil }
        let type = item.supportedContentTypes.first ?? .data
        let ext = type.preferredFilenameExtension ?? "bin"
        let prefix = type.conforms(to: .movie) ? "VID" : "IMG"
        let name = "\(prefix)_\(Int(Date().timeIntervalSince1970)).\(ext)"
        let dst = outgoing.appendingPathComponent(UUID().uuidString)
        guard (try? data.write(to: dst, options: [.completeFileProtection])) != nil else { return nil }
        let mime = type.preferredMIMEType ?? mime(for: name)
        return StagedFile(url: dst, name: name, size: Int64(data.count), mime: mime, thumb: thumb(dst, mime: mime))
    }
}

struct StagedStrip: View {
    let files: [StagedFile]
    let onRemove: (UUID) -> Void
    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 10) {
                ForEach(files) { f in
                    ZStack(alignment: .topTrailing) {
                        if f.isMedia {
                            ZStack(alignment: .bottomLeading) {
                                Color.black.opacity(0.30)
                                if let t = f.thumb { Image(uiImage: t).resizable().scaledToFill().frame(width: 100, height: 100).clipped() }
                                if f.mime.hasPrefix("video/") { PlayBadge().frame(maxWidth: .infinity, maxHeight: .infinity) }
                                LinearGradient(colors: [.clear, .black.opacity(0.65)], startPoint: .top, endPoint: .bottom).frame(height: 32).frame(maxHeight: .infinity, alignment: .bottom)
                                ClText(formatBytes(f.size), nunito(9.5, "SemiBold", 12), color: .white.opacity(0.85)).padding(.leading, 8).padding(.bottom, 6)
                            }
                            .frame(width: 100, height: 100)
                        } else {
                            VStack(alignment: .leading) {
                                ClIconView(icon: .fileText, size: 18, color: Cl.Colors.lume).frame(width: 36, height: 36).background(Cl.Colors.lumeTint, in: RoundedRectangle(cornerRadius: 12))
                                Spacer()
                                ClText(f.name, nunito(12, "SemiBold", 15), color: Cl.Colors.text, lines: 1)
                                ClText(formatBytes(f.size), nunito(10, "Regular", 13), color: Cl.Colors.faint).padding(.top, 2)
                            }
                            .padding(12)
                            .frame(width: 158, height: 100, alignment: .leading)
                            .background(Cl.Colors.deep)
                        }
                        // Touch has no hover: the remove button is always shown (desktop reveals it on hover).
                        Button { onRemove(f.id) } label: {
                            ClIconView(icon: .close, size: 14, color: .white.opacity(0.8), strokeWidth: 2.6).frame(width: 22, height: 22).background(Color.black.opacity(0.55), in: Circle())
                        }
                        .accessibilityLabel("Remove \(f.name)")
                        .padding(6)
                    }
                    .clipShape(RoundedRectangle(cornerRadius: 16, style: .continuous))
                    .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Cl.Colors.border, lineWidth: 1))
                }
            }
            .padding(2)
        }
    }
}

/// Exports decrypted bytes through the system's save sheet (desktop A20: the sanitized filename).
struct SaveExporter: UIViewControllerRepresentable {
    let url: URL
    let onDone: () -> Void
    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let vc = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
        vc.delegate = context.coordinator
        return vc
    }
    func updateUIViewController(_ vc: UIDocumentPickerViewController, context: Context) {}
    func makeCoordinator() -> Coordinator { Coordinator(onDone) }
    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let onDone: () -> Void
        init(_ f: @escaping () -> Void) { onDone = f }
        func documentPicker(_ c: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) { onDone() }
        func documentPickerWasCancelled(_ c: UIDocumentPickerViewController) { onDone() }
    }
}


/// scroll-fix-2 (iOS twin of Android's `LocalFeedScrolling` + `MEDIA_DWELL_MS`; **written blind, not compiled**). SwiftUI's iOS 16 `ScrollView` has no scroll-phase
/// callback, so "the feed is moving" is inferred from how fast rows appear: three or more rows entering within 300 ms is a fling (a slow drag brings one row
/// in per second or so; an arrival at the bottom is one row). The first second after a thread opens is ignored (its first screenful appears at once).
@MainActor enum FeedActivity {
    static let dwellNanos: UInt64 = 150_000_000
    private static var times: [CFAbsoluteTime] = []
    private static var armedAfter: CFAbsoluteTime = 0
    /// Call when a thread opens.
    static func arm() { times.removeAll(); armedAfter = CFAbsoluteTimeGetCurrent() + 1.0 }
    /// Call from every feed row's `onAppear`.
    static func noteRowAppeared() {
        let now = CFAbsoluteTimeGetCurrent()
        if now < armedAfter { return }
        times.append(now)
        if times.count > 8 { times.removeFirst(times.count - 8) }
    }
    static var moving: Bool {
        let now = CFAbsoluteTimeGetCurrent()
        return times.filter { now - $0 < 0.3 }.count >= 3
    }
}

/// Identity for `MediaAudioSession` (a voice note / audio clip holds the session while it plays).
final class SessionToken {}
