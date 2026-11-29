import SwiftUI
import ImageIO
import PhotosUI

/// What a received GIF / animated WebP became: the playing image (nil when it is not to move), its first frame, and whether it is an animation
/// shown frozen (over the budget, refused, or not asked to play): that one wears the "GIF" tag.
struct GifDecoded {
    var animated: UIImage?
    var still: UIImage?
    var frozen: Bool
}

/// gif-freeze: every decode of a PEER's animated picture for chat goes through here. The old path built a `UIImage.animatedImage` from up to 300
/// FULL-SIZE frames (a 4000 x 4000 GIF = 19 GB, a 1080p one = 2.5 GB) on every appearance, which got the app killed (a hang, then a relaunch).
/// Now: header-only `GifGuard` plan first (canvas, frame count, bytes, canvas x frames work), then the core's compositing decoder with a byte
/// budget (frames shrunk and thinned to fit), and a still of the first frame via ImageIO's downsampling when it may not play.
enum BoundedGif {
    /// What ONE chat animation's decoded frames may take (the core shrinks / thins the frames to fit).
    static let frameBudget = 24 * 1024 * 1024

    /// The longest side the frames are decoded at for a view `points` wide: pixels, never beyond 960 (the biggest GIF box is 400 pt).
    static func maxPx(points: CGFloat) -> CGFloat { min(960, max(64, (points * UIScreen.main.scale).rounded())) }

    /// Side that keeps `frames` frames of a square-ish picture inside `budget` bytes (the core also enforces the budget; this keeps ImageIO's
    /// APNG fallback bounded too).
    static func side(maxPx: CGFloat, frames: Int, budget: Int) -> CGFloat {
        let kept = max(2, min(frames, AnimatedMedia.maxFrames))
        return max(64, min(maxPx, CGFloat((Double(budget) / (4.0 * Double(kept))).squareRoot())))
    }

    /// The first frame, downsampled by ImageIO to `maxPx` (never the whole canvas at full size). nil when the plan refuses the canvas.
    static func firstFrame(_ data: Data, maxPx: CGFloat) -> UIImage? {
        guard GifGuard.stillAllowed(data), let src = CGImageSourceCreateWithData(data as CFData, nil), CGImageSourceGetCount(src) > 0 else { return nil }
        let o: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                                  kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: Int(maxPx)]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, o as CFDictionary).map { UIImage(cgImage: $0) }
    }

    /// The frames of an animation that `GifGuard` allows, as ONE `UIImage` (frame times averaged), plus its first frame. (nil, nil) otherwise.
    static func animatedImage(_ data: Data, maxPx: CGFloat, budget: Int = frameBudget) -> (animated: UIImage?, first: UIImage?) {
        let v = GifGuard.plan(data)
        guard v.plan == .animate,
              let a = AnimatedMedia.decode(data, maxPx: side(maxPx: maxPx, frames: v.frames, budget: budget), budget: budget), a.frames.count > 1 else { return (nil, nil) }
        let imgs = a.frames.map { UIImage(cgImage: $0) }
        return (UIImage.animatedImage(with: imgs, duration: a.total), imgs.first)
    }

    /// Decode `data` for display. `animate` false (Reduce Motion, "only when tapped", no free playing slot) decodes the first frame ONLY.
    static func decode(_ data: Data, animate: Bool, maxPx: CGFloat) -> GifDecoded {
        let v = GifGuard.plan(data)
        switch v.plan {
        case .refuse: return GifDecoded(animated: nil, still: nil, frozen: true)
        case .notAnimated: return GifDecoded(animated: nil, still: ImageGuard.image(data, maxSide: Int(maxPx)), frozen: false)
        case .still: return GifDecoded(animated: nil, still: firstFrame(data, maxPx: maxPx), frozen: true)
        case .animate:
            if animate {
                let r = animatedImage(data, maxPx: maxPx)
                if let a = r.animated { return GifDecoded(animated: a, still: r.first, frozen: false) }
            }
            return GifDecoded(animated: nil, still: firstFrame(data, maxPx: maxPx), frozen: true)
        }
    }
}

/// Frames of an animated GIF or WebP (first frame alone for a still image): the bounded path above, playing.
func decodeAnimated(_ data: Data) -> (UIImage?, UIImage?) {
    let r = BoundedGif.decode(data, animate: true, maxPx: BoundedGif.maxPx(points: 400))
    return (r.animated, r.still)
}

/// The small "GIF" tag on a GIF that is not moving (frozen by Reduce Motion / the animated-images setting, over the budget, or waiting for a free slot).
struct GifTag: View {
    var body: some View {
        Text("GIF").font(.custom("Nunito-ExtraBold", size: 11)).foregroundStyle(.white).padding(.horizontal, 5).padding(.vertical, 2)
            .background(Color.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 5)).padding(6)
            .accessibilityHidden(true)
    }
}

extension View {
    /// gif-freeze: holds one of the app-wide "moving GIF" slots (`GifGuard.maxPlaying`) while `want` and on screen; `granted` says whether this view
    /// may move. A tap (`force`) always plays (the person asked), the rest wait for a slot and keep their still + "GIF" tag.
    func gifSlot(want: Bool, force: Bool = false, granted: Binding<Bool>) -> some View {
        self.onAppear { if want && !granted.wrappedValue { granted.wrappedValue = GifPlayingSlots.tryAcquire(force: force) } }
            .onChange(of: want) { w in
                if w && !granted.wrappedValue { granted.wrappedValue = GifPlayingSlots.tryAcquire(force: force) }
                else if !w && granted.wrappedValue { GifPlayingSlots.release(); granted.wrappedValue = false }
            }
            .onDisappear { if granted.wrappedValue { GifPlayingSlots.release(); granted.wrappedValue = false } }
    }
}

/// A KLIPY media view: loads from KLIPY (only when allowed), animated unless reduced motion.
struct KlipyMediaView: View {
    let media: KlipyMediaFfi
    let label: String
    var force = false
    /// False = frozen on the first frame (the Appearance toggle, in a message).
    var animate = true
    /// A message (not the picker grid / the lightbox): at most `GifGuard.maxPlaying` GIFs move at once across the chat.
    var limitPlaying = false
    var onFailed: (() -> Void)? = nil
    @ClReduceMotion private var reduce
    @State private var animated: UIImage?
    @State private var still: UIImage?
    @State private var failed = false
    @State private var slot = false
    private var moving: Bool { animated != nil && !reduce && animate && (!limitPlaying || slot) }
    var body: some View {
        ZStack {
            Cl.Colors.bright.opacity(0.04)
            if let animated, moving { AnimatedImage(image: animated) }
            else if let still { Image(uiImage: still).resizable().scaledToFill() }
            else if failed { ClText("Couldn’t load this GIF from KLIPY.", Cl.Roles.caption, tone: .tertiary).multilineTextAlignment(.center).padding(8) }
        }
        .clipped()
        .overlay(alignment: .bottomLeading) {
            if (limitPlaying && animate && !reduce && animated != nil && !slot) || (animated == nil && still != nil && !failed) { GifTag() }
        }
        .gifSlot(want: limitPlaying && animate && !reduce && animated != nil, granted: $slot)
        .accessibilityLabel(label)
        .task(id: media.url + (force ? "!" : "")) {
            do {
                // media lane KlipyPool: decoded GIFs are cached (24 MiB LRU) and at most 3 decode at once, so scrolling a
                // grid does not start 24 decodes together and coming back to a tile paints at once.
                if !force, let hit = KlipyPool.shared.cached(media.url) { animated = hit.0; still = hit.1; return }
                let data = try await Core.shared.engine.klipyMedia(url: media.url, force: force)
                let (a, s) = await KlipyPool.shared.decode(media.url, data)
                if Task.isCancelled { return }
                animated = a; still = s
            } catch { failed = true; onFailed?() }
        }
    }
}

/// The GIF tab of the media picker — desktop GifPicker: Saved and KLIPY (opt-in notice,
/// "Search KLIPY", trending / search in pages of 24, star to save, "Powered by KLIPY").
struct GifTab: View {
    let onSend: (KlipyGifFfi) -> Void
    /// Saved GIF FILES (desktop's local favorites): (bytes, file name, mime). Nil hides them.
    var onSendFile: ((Data, String, String) -> Void)? = nil
    private var engine: ClEngine { Core.shared.engine }
    @ObservedObject private var core = Core.shared
    @State private var files = Core.shared.engine.savedGifFiles()
    @State private var importItem: PhotosPickerItem?
    @State private var importing = false
    @State private var savedNotice: String?
    @State private var enabled = Core.shared.engine.klipyEnabled()
    @State private var tab = (Core.shared.engine.klipyEnabled() || !Core.shared.engine.klipyNoticeDismissed()) ? "klipy" : "saved"
    @State private var saved = Core.shared.engine.savedGifs()
    @State private var query = ""
    @State private var results: [KlipyItemFfi] = []
    @State private var page: UInt32 = 1
    @State private var hasNext = false
    @State private var loading = false
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                ForEach([("saved", "Saved"), ("klipy", "KLIPY")], id: \.0) { id, label in
                    let on = tab == id
                    Button { tab = id } label: {
                        ClText(label, Cl.Roles.caption, tone: on ? .accent : .secondary)
                            .padding(.horizontal, 14).padding(.vertical, 6)
                            .background(on ? Cl.Colors.lume.opacity(0.14) : Cl.Colors.surface, in: Capsule())
                            .overlay(Capsule().stroke(on ? Cl.Colors.lume.opacity(0.35) : Cl.Colors.border, lineWidth: 1))
                    }
                    .buttonStyle(.plain).accessibilityLabel("\(label) GIFs")
                }
                if tab == "saved" && onSendFile != nil {
                    Spacer(minLength: 0)
                    // Desktop "Add GIF from file".
                    PhotosPicker(selection: $importItem, matching: .images) {
                        ClIconView(icon: .plus, size: 15, color: importing ? Cl.Colors.faint : Cl.Colors.muted)
                            .frame(width: 32, height: 32)
                            .background(Cl.Colors.surface, in: Circle())
                            .overlay(Circle().stroke(Cl.Colors.border, lineWidth: 1))
                    }
                    .disabled(importing)
                    .accessibilityLabel("Add GIF from file")
                }
            }
            .padding(.horizontal, 12)
            if tab == "saved" {
                let shownFiles = onSendFile != nil ? files : []
                if let savedNotice { ClText(savedNotice, Cl.Roles.caption, tone: .careful).padding(.horizontal, 16) }
                if saved.isEmpty && shownFiles.isEmpty {
                    message("🎞️", onSendFile != nil
                        ? "No favorite GIFs yet. Tap + to add a GIF from your device\(engine.klipyAvailable() ? ", or favorite one from KLIPY" : "")."
                        : "No favorite GIFs yet. Star one on the KLIPY tab to keep it here.")
                } else {
                    grid {
                        ForEach(shownFiles, id: \.id) { f in savedFileTile(f) }
                        ForEach(saved, id: \.slug) { g in savedTile(g) }
                    }
                }
            } else if !engine.klipyAvailable() {
                message("🎞️", klipyUnavailableText())
            } else if !enabled {
                VStack(alignment: .leading, spacing: 12) {
                    ClText(klipyNoticeText(), Cl.Roles.body, tone: .secondary)
                    HStack(spacing: 8) {
                        ClButton("Turn on", size: .sm) { engine.setKlipyEnabled(on: true); engine.dismissKlipyNotice(); enabled = true }
                        ClButton("Not now", variant: .ghost, size: .sm) { engine.dismissKlipyNotice(); tab = "saved" }
                    }
                }
                .padding(20)
            } else {
                HStack(spacing: 8) {
                    ClIconView(icon: .search, size: 16, color: Cl.Colors.muted)
                    // KLIPY requires this placeholder.
                    TextField("Search KLIPY", text: $query).font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                }
                .padding(.horizontal, 12).padding(.vertical, 10)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                .padding(.horizontal, 12)
                if let error {
                    HStack { ClText(error, Cl.Roles.caption, tone: .careful); ClButton("Retry", variant: .link, size: .sm) { Task { await load(query, 1) } } }.padding(.horizontal, 16)
                }
                grid {
                    ForEach(results, id: \.gif.slug) { it in klipyTile(it) }
                    // media lane: skeleton tiles while page 1 is in flight (no blank sheet).
                    if loading && results.isEmpty { ForEach(0..<9, id: \.self) { i in GifSkeleton(i: i) } }
                    if hasNext { Color.clear.frame(height: 1).onAppear { if !loading { Task { await load(query, page + 1) } } } }
                }
                ClText("Powered by KLIPY", Cl.Roles.caption, tone: .tertiary).frame(maxWidth: .infinity)
            }
        }
        .onReceive(core.events) { e in
            if case let .ownDataChanged(slot) = e, slot == "gif_library" { files = engine.savedGifFiles(); saved = engine.savedGifs() }
        }
        .onChange(of: importItem) { item in
            guard let item else { return }
            importItem = nil
            Task {
                importing = true; savedNotice = nil
                do {
                    guard let data = try await item.loadTransferable(type: Data.self) else { throw CancellationError() }
                    _ = try engine.addSavedGifFile(bytes: data, label: nil)
                    files = engine.savedGifFiles()
                } catch is CancellationError { savedNotice = "Could not add that GIF." }
                catch { savedNotice = errorText(error) }
                importing = false
            }
        }
        // Type-as-you-search, debounced 400 ms (desktop); a new query or opting in starts at page 1.
        // Desktop GifPicker `useEffect(() => syncNow())`: opening the picker pulls the GIF library slot.
        .task { Task.detached { Core.shared.engine.ownSyncSurface(surface: "gifs") } }
        .task(id: "\(enabled)|\(tab)|\(query)") {
            guard enabled, tab == "klipy", engine.klipyAvailable() else { return }
            // Instant paint: the core's cached page (trending is pre-warmed by klipyPrefetch) shows with no wait; only a typed
            // query is debounced (desktop 400 ms) — an empty / unchanged one used to wait 400 ms before the first request.
            if !query.trimmingCharacters(in: .whitespaces).isEmpty { try? await Task.sleep(nanoseconds: 400_000_000) }
            if Task.isCancelled { return }
            await load(query, 1)
        }
    }

    private func load(_ q: String, _ p: UInt32) async {
        if p == 1, let cached = engine.klipyPeek(query: q, page: 1) {
            results = cached.items; hasNext = cached.hasNext; page = 1
            if cached.fresh { error = nil; return }
        }
        loading = true; error = nil
        do {
            let r = try await engine.klipySearch(query: q, page: p)
            if p == 1 { results = r.items } else { results += r.items }
            hasNext = r.hasNext; page = p
        } catch { self.error = errorText(error) }
        loading = false
    }

    private func toggleSave(_ g: KlipyGifFfi, _ now: Bool) {
        try? engine.setGifSaved(gif: g, saved: now)
        saved = engine.savedGifs()
        if let i = results.firstIndex(where: { $0.gif.slug == g.slug }) { results[i] = KlipyItemFfi(gif: results[i].gif, preview: results[i].preview, saved: now) }
    }

    private func grid<C: View>(@ViewBuilder _ content: () -> C) -> some View {
        ScrollView { LazyVGrid(columns: [GridItem(.flexible(), spacing: 6), GridItem(.flexible(), spacing: 6)], spacing: 6) { content() }.padding(.horizontal, 8) }
    }

    private func message(_ glyph: String, _ text: String) -> some View {
        VStack(spacing: 8) { Text(glyph).font(.system(size: 28)); ClText(text, Cl.Roles.body, tone: .tertiary).multilineTextAlignment(.center) }
            .frame(maxWidth: .infinity).padding(28)
    }

    private func klipyTile(_ it: KlipyItemFfi) -> some View {
        let label = it.gif.title ?? "GIF"
        return Button { onSend(it.gif) } label: {
            KlipyMediaView(media: it.preview, label: label)
                .aspectRatio(min(1.8, max(0.6, CGFloat(it.preview.width) / CGFloat(it.preview.height))), contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay(alignment: .topTrailing) { star(it.saved) { toggleSave(it.gif, !it.saved) } }
        }
        .buttonStyle(.plain).accessibilityLabel("Send \(label)")
    }

    private func savedTile(_ g: KlipyGifFfi) -> some View {
        let label = g.title ?? "GIF"
        return Button { onSend(g) } label: {
            Group {
                // Not opted in: a still tile ("KLIPY" + title) — nothing is requested (contract §7).
                if enabled { KlipyMediaView(media: g.media, label: label) }
                else { VStack(spacing: 4) { ClText("KLIPY", Cl.Roles.sectionLabel, tone: .tertiary); ClText(label, Cl.Roles.caption, tone: .secondary, lines: 2) }.frame(maxWidth: .infinity, maxHeight: .infinity).background(Cl.Colors.surface) }
            }
            .aspectRatio(min(1.8, max(0.6, CGFloat(g.media.width) / CGFloat(g.media.height))), contentMode: .fit)
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .overlay(alignment: .topTrailing) { star(true) { toggleSave(g, false) } }
        }
        .buttonStyle(.plain).accessibilityLabel("Send \(label)")
    }

    private func savedFileTile(_ f: SavedGifFileFfi) -> some View {
        let label = f.label ?? "GIF"
        return Button {
            guard let send = onSendFile else { return }
            do {
                let b = try engine.savedGifBytes(id: f.id)
                send(b.bytes, f.label ?? (f.mime == "image/gif" ? "animation.gif" : "image." + (f.mime.split(separator: "/").last.map(String.init) ?? "gif")), f.mime)
            } catch { savedNotice = "Could not load that GIF. It may be missing or corrupted." }
        } label: {
            SavedGifFileView(id: f.id, label: label)
                .aspectRatio(1, contentMode: .fit)
                .clipShape(RoundedRectangle(cornerRadius: 8))
                .overlay(alignment: .topTrailing) { star(true) { try? engine.removeSavedGif(id: f.id); files = engine.savedGifFiles() } }
        }
        .buttonStyle(.plain).accessibilityLabel("Send \(label)")
    }

    private func star(_ saved: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ClIconView(icon: .star, size: 15, color: saved ? Cl.Colors.glow : .white).frame(width: 30, height: 30).background(Color.black.opacity(0.45), in: Circle())
        }
        .buttonStyle(.plain).padding(4).accessibilityLabel(saved ? "Remove from favorites" : "Add to favorites")
    }
}

/// A saved GIF file (desktop SavedLocalThumb): decrypted on demand, animated unless reduced motion.
struct SavedGifFileView: View {
    let id: String
    let label: String
    @ClReduceMotion private var reduce
    @State private var animated: UIImage?
    @State private var still: UIImage?
    @State private var failed = false
    var body: some View {
        ZStack {
            Cl.Colors.bright.opacity(0.04)
            if let animated, !reduce { AnimatedImage(image: animated) }
            else if let still { Image(uiImage: still).resizable().scaledToFill() }
            else if failed { ClText("Couldn’t load this GIF.", Cl.Roles.caption, tone: .tertiary).multilineTextAlignment(.center).padding(8) }
        }
        .clipped()
        .accessibilityLabel(label)
        .task(id: id) {
            guard let b = try? Core.shared.engine.savedGifBytes(id: id) else { failed = true; return }
            let (a, s) = await Task.detached { decodeAnimated(b.bytes) }.value
            animated = a; still = s
        }
    }
}

/// A `klipy_gif` message (contract §6): invalid → "This GIF couldn’t be shown." (nothing loads);
/// opted in → load; not opted in → "GIF from KLIPY — tap to load" + "Always load KLIPY GIFs".
struct KlipyGifMessage: View {
    let gif: KlipyGifFfi?
    let onLongPress: () -> Void
    @State private var enabled = Core.shared.engine.klipyEnabled()
    @State private var tapped = false
    @State private var failed = false
    @State private var retry = 0
    @State private var viewer = false
    @State private var started = false
    @State private var fav = false

    var body: some View {
        if let gif {
            let s = min(1, 300 / CGFloat(gif.media.width), 300 / CGFloat(gif.media.height))
            let size = CGSize(width: CGFloat(gif.media.width) * s, height: CGFloat(gif.media.height) * s)
            // A stored `klipy_gif` can be favourited (desktop bookmark); a KLIPY link in text cannot.
            let favouritable = gif.slug != "link"
            let auto = autoplayGifs()
            if !enabled && !tapped {
                VStack(spacing: 6) {
                    ClText("GIF from KLIPY — tap to load", Cl.Roles.body, tone: .secondary).multilineTextAlignment(.center)
                    Button { Core.shared.engine.setKlipyEnabled(on: true); enabled = true } label: { ClText("Always load KLIPY GIFs", Cl.Roles.caption, tone: .accent) }.buttonStyle(.plain)
                }
                // A KLIPY LINK in a message's text (desktop KlipyLinkEmbed): a 240 × 110 tap card; the GIF itself at its own shape inside 300 × 300.
                .padding(12).frame(width: gif.slug == "link" ? 240 : size.width, height: gif.slug == "link" ? 110 : size.height)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .contentShape(Rectangle())
                .onTapGesture { tapped = true }
                .onLongPressGesture(minimumDuration: 0.34, perform: onLongPress)
            } else {
                KlipyMediaView(media: gif.media, label: gif.title ?? "GIF", force: !enabled, animate: auto || started, limitPlaying: true) { failed = true }
                    .id(retry)
                    .frame(width: size.width, height: size.height)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
                    .overlay(alignment: .bottom) { if failed { ClText("Retry", Cl.Roles.caption, tone: .accent).padding(8) } }
                    .overlay {
                        if !auto && !started && !failed { ClIconView(icon: .play, size: 16, color: .white).frame(width: 36, height: 36).background(Color.black.opacity(0.45), in: Circle()) }
                    }
                    .overlay(alignment: .topTrailing) {
                        if favouritable && !failed {
                            Button { fav.toggle(); try? Core.shared.engine.setGifSaved(gif: gif, saved: fav) } label: {
                                ClIconView(icon: .star, size: 15, color: fav ? Cl.Colors.glow : .white).frame(width: 30, height: 30).background(Color.black.opacity(0.45), in: Circle())
                            }.buttonStyle(.plain).padding(4).accessibilityLabel(fav ? "Remove from favorites" : "Add to favorites")
                        }
                    }
                    .contentShape(Rectangle())
                    .onTapGesture { if failed { failed = false; retry += 1 } else if !auto && !started { started = true } else { viewer = true } }
                    .onLongPressGesture(minimumDuration: 0.34, perform: onLongPress)
                    .onAppear { if favouritable { fav = Core.shared.engine.isGifSaved(slug: gif.slug) } }
                    .fullScreenCover(isPresented: $viewer) {
                        MediaLightbox(favourite: favouritable ? fav : nil, onFavourite: { fav.toggle(); try? Core.shared.engine.setGifSaved(gif: gif, saved: fav) }, onClose: { viewer = false }) {
                            KlipyMediaView(media: gif.media, label: gif.title ?? "GIF", force: !enabled, animate: true)
                                .aspectRatio(CGFloat(gif.media.width) / CGFloat(gif.media.height), contentMode: .fit).clipShape(RoundedRectangle(cornerRadius: 10))
                        }
                    }
            }
        } else {
            ClText("This GIF couldn’t be shown.", Cl.Roles.body, tone: .tertiary)
        }
    }
}


/// A pulsing placeholder tile (media lane skeletons); still under Reduce Motion.
private struct GifSkeleton: View {
    let i: Int
    @ClReduceMotion private var reduce
    @State private var on = false
    var body: some View {
        RoundedRectangle(cornerRadius: 10).fill(Cl.Colors.surface.opacity(on ? 1 : 0.55))
            .frame(height: [96, 128, 110][i % 3])
            .onAppear { if !reduce && !ClStill.on { withAnimation(.easeInOut(duration: 0.8).repeatForever(autoreverses: true).delay(Double(i % 3) * 0.12)) { on = true } } }
            .accessibilityHidden(true)
    }
}


/// Decoded KLIPY media: an LRU cache by cost (≈ bytes of the frames) and a decode gate of 3 at a time.
final class KlipyPool {
    static let shared = KlipyPool()
    private final class Box { let a: UIImage?; let s: UIImage?; init(_ a: UIImage?, _ s: UIImage?) { self.a = a; self.s = s } }
    private let cache: NSCache<NSString, Box> = { let c = NSCache<NSString, Box>(); c.totalCostLimit = DeviceClass.cacheBytes(24 * 1024 * 1024); return c }()
    private let gate = DispatchSemaphore(value: 3)
    func cached(_ url: String) -> (UIImage?, UIImage?)? { cache.object(forKey: url as NSString).map { ($0.a, $0.s) } }
    func decode(_ url: String, _ data: Data) async -> (UIImage?, UIImage?) {
        await Task.detached(priority: .utility) { [self] in
            gate.wait(); defer { gate.signal() }
            let (a, s) = decodeAnimated(data)
            let px = (a?.images?.count ?? 1) * Int((s?.size.width ?? 64) * (s?.size.height ?? 64) * (s?.scale ?? 1) * (s?.scale ?? 1)) * 4
            cache.setObject(Box(a, s), forKey: url as NSString, cost: px)
            return (a, s)
        }.value
    }
}
