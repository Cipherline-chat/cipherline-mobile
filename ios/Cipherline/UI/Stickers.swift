import PhotosUI
import SwiftUI
import UIKit

extension ClIcon {
    /// A sticker glyph (a folded-corner square with a smile), drawn on the 24-unit grid like the other app icons.
    static let stickerGlyph = ClIcon(paths: [
        .init(d: "M5 3L15.5 3L21 8.5L21 19C21 20.105 20.105 21 19 21L5 21C3.895 21 3 20.105 3 19L3 5C3 3.895 3.895 3 5 3Z", fill: false, stroke: true),
        .init(d: "M15 3L15 7C15 8.105 15.895 9 17 9L21 9", fill: false, stroke: true),
        .init(d: "M8 13L8.01 13M16 13L16.01 13", fill: false, stroke: true),
        .init(d: "M10 16C10 16 10.8 17 12 17C13.3 17 14 16 14 16", fill: false, stroke: true),
    ])
}

/// The sticker a text message carries (stickers ride a `text` message; desktop never edits one). Cheap for every other row.
func stickerOf(_ m: MessageFfi) -> StickerFfi? {
    m.kind == "text" && m.contentJson.contains("\"sticker\"") ? stickerFromContent(contentJson: m.contentJson) : nil
}

/// Stickers (desktop `components/stickers/*`, `utils/stickers/*`; spec docs/specs/stickers-mobile.md). The core owns the wire format, My
/// stickers, the server lists, the encrypted images and sending; this file draws images, the picker tab, the message, the viewer sheet,
/// the settings card and the server page, and shrinks pictures on the phone (fit inside 320 px, never cropped, never enlarged, under 512 KB).
enum Stickers {
    static let libraryMax = 100
    static let maxBytes = 512 * 1024
    static let fitPx: CGFloat = 320
    static let inputMaxBytes = 25 * 1024 * 1024
    private static let cache = NSCache<NSString, NSData>()
    /// When the cross-server index was last read this session (nil = never).
    @MainActor static var allLoadedAt: Date?

    /// Ids are content hashes / UUIDs and a sticker's image never changes under its id, so a cached image is never stale.
    static func cached(_ source: String, _ id: String) -> Data? { cache.object(forKey: "\(source)/\(id)" as NSString) as Data? }

    static func load(_ source: String, _ id: String, _ serverId: String?) async -> Data? {
        if let d = cached(source, id) { return d }
        // A server sticker that cannot load YET (offline, a blip, resume from sleep) is unknown, never "not available": it retries on the core's
        // back-off (2s, 8s, 20s, 60s, then every 120s) until the view leaves the screen (the task is cancelled). A personal one is here or it is not.
        var attempt: UInt32 = 0
        while true {
            if let img = await Core.shared.engine.stickerImage(source: source, id: id, serverId: serverId) {
                cache.setObject(img.bytes as NSData, forKey: "\(source)/\(id)" as NSString, cost: img.bytes.count)
                return img.bytes
            }
            if source == "personal" || Task.isCancelled { return nil }
            let ms = Core.shared.engine.emojiRetryDelayMs(attempt: attempt); attempt += 1
            try? await Task.sleep(nanoseconds: ms * 1_000_000)
        }
    }

    static func suggestName(_ raw: String) -> String {
        let n = PersonalEmojis.suggestName(raw)
        guard n.hasSuffix("_emoji") else { return n }
        let base = String(n.dropLast("_emoji".count))
        return base.count < 2 ? "sticker" : base
    }

    /// Shrink a picture to fit inside 320 px (aspect kept, never cropped, never enlarged); metadata is dropped by re-encoding. iOS has no
    /// WebP encoder: a still is PNG when that fits 512 KB (transparency kept), else JPEG at falling quality. An animated GIF/WebP that already
    /// fits 512 KB is kept as it is (no animation encoder here); a bigger one keeps only its first frame.
    static func process(_ src: Data) throws -> PersonalEmojis.Processed {
        struct Failure: LocalizedError { let errorDescription: String? }
        if src.count > inputMaxBytes { throw Failure(errorDescription: "That file is bigger than 25 MB.") }
        let isAnimated = (CGImageSourceCreateWithData(src as CFData, nil).map { CGImageSourceGetCount($0) } ?? 0) > 1
        if isAnimated && src.count <= maxBytes { return PersonalEmojis.Processed(bytes: src, animated: true, framesLost: false) }
        guard let source = CGImageSourceCreateWithData(src as CFData, nil),
              let cg = CGImageSourceCreateThumbnailAtIndex(source, 0, [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: Int(fitPx)] as CFDictionary)
        else { throw Failure(errorDescription: "Something went wrong processing that picture.") }
        let img = UIImage(cgImage: cg)
        if let png = img.pngData(), png.count <= maxBytes { return PersonalEmojis.Processed(bytes: png, animated: false, framesLost: isAnimated) }
        for q in [0.92, 0.82, 0.7, 0.55, 0.4] {
            if let j = img.jpegData(compressionQuality: q), j.count <= maxBytes { return PersonalEmojis.Processed(bytes: j, animated: false, framesLost: isAnimated) }
        }
        throw Failure(errorDescription: "That picture is too big to shrink into a sticker.")
    }
}

/// One sticker image (desktop `StickerImage`): a gentle pulse while it loads, the image when resolved, and a labelled dashed placeholder when it
/// is gone (deleted from its server, or never received on this device): never a broken image. Animated ones obey the accessibility "Animated
/// images" setting and reduced motion (a still first frame otherwise; the viewer sheet plays it).
struct StickerImageView: View {
    let source: String
    let id: String
    let serverId: String?
    let name: String
    var glyph: CGFloat = 40
    var forcePlay = false
    @ClReduceMotion private var reduce
    @State private var image: UIImage?
    @State private var state = "loading"
    @State private var done = false
    @State private var version = 0
    @State private var retry = 0
    var body: some View { ClTracked { content } }   // a placeholder drawn before a theme switch repaints in place

    @ViewBuilder private var content: some View {
        let T = ClTheme.here(island: false).tokens
        Group {
            if let img = image {
                if img.images != nil && (forcePlay || (!reduce && A11yStore.shared.imageMode("sticker") == "always")) { AnimatedImage(image: img).scaledToFit() }
                else { Image(uiImage: img.images?.first ?? img).resizable().scaledToFit() }
            } else if state == "unavailable" || (state == "resolved" && done && source == "personal") {
                VStack(spacing: 2) {
                    ClIconView(icon: .stickerGlyph, size: glyph, color: T.colorsFaint)
                    if glyph >= 32 { ClText(name, Cl.Roles.caption, tone: .tertiary, lines: 1) }
                }
                .padding(4).frame(maxWidth: .infinity, maxHeight: .infinity)
                .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(T.colorsBorder, style: StrokeStyle(lineWidth: 1, dash: [4, 3])))
                .accessibilityLabel("Sticker \"\(name)\" is not available")
                .onTapGesture { if state == "resolved" { retry += 1 } }
            } else {
                RoundedRectangle(cornerRadius: 14).fill(T.colorsSurface).overlay(ClIconView(icon: .stickerGlyph, size: glyph, color: T.colorsFaint)).opacity(0.7)
            }
        }
        .accessibilityLabel("Sticker: \(name)")
        .task(id: "\(source)/\(id)#\(version)#\(retry)") {
            let (s, i, sid) = (source, id, serverId)
            state = Core.shared.engine.stickerState(source: s, id: i, serverId: sid)
            if state == "loading", let sid { Core.shared.engine.ensureServerStickers(serverId: sid) }   // single-flight per server, retried on the core's back-off; the list arrives as ownDataChanged
            if state == "resolved" {
                if let d = await Stickers.load(s, i, sid) { image = await Task.detached { PersonalEmojis.animated(d) ?? ImageGuard.image(d) }.value }
                done = true
            }
        }
        .onReceive(Core.shared.events) { e in
            if image == nil, case .ownDataChanged = e { version += 1 }
            if image == nil, case .messagesChanged = e { version += 1 }
        }
    }

}

/// A sticker message in the feed (desktop `StickerMessage`): the image at 160, no text and no card. Tap opens the sticker sheet.
struct StickerMessageView: View {
    let sticker: StickerFfi
    let onLongPress: () -> Void
    @State private var sheet = false
    var body: some View {
        StickerImageView(source: sticker.source, id: sticker.id, serverId: sticker.serverId, name: sticker.name, glyph: 48)
            .frame(width: 160, height: 160)
            .contentShape(Rectangle())
            .onTapGesture { sheet = true }
            .onLongPressGesture(minimumDuration: 0.35) { onLongPress() }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel("Sticker: \(sticker.name)")
            .accessibilityHint("Opens the sticker")
            .accessibilityAddTraits(.isButton)
            .sheet(isPresented: $sheet) { ClPopupHost { StickerSheetView(sticker: sticker, onClose: { sheet = false }) } }
    }
}

/// Tap on a sticker: a large preview (animated ones play here), its name, and "Add to My stickers" (desktop's message-menu item, here on the
/// sticker itself too: a phone has no right-click).
struct StickerSheetView: View {
    let sticker: StickerFfi
    let onClose: () -> Void
    @State private var mine = false
    @State private var busy = false
    @State private var note: String?
    var body: some View {
        VStack(spacing: 10) {
            StickerImageView(source: sticker.source, id: sticker.id, serverId: sticker.serverId, name: sticker.name, glyph: 64, forcePlay: true)
                .frame(width: 240, height: 240)
            ClText(sticker.name, Cl.Roles.modalTitle, lines: 1)
            ClText(sticker.source == "server" ? "A server sticker" : "A sticker", Cl.Roles.caption, tone: .tertiary)
            if let note { ClText(note, Cl.Roles.bodySm, tone: .secondary).multilineTextAlignment(.center) }
            // At a large text size the two buttons stack instead of squeezing a label.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) { addButton; closeButton }
                VStack(spacing: 8) { addButton; closeButton }
            }
        }
        .padding(20).frame(maxWidth: .infinity)
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onAppear { mine = Core.shared.engine.isMySticker(id: sticker.id) }
        .clHugSheet()
    }

    private var addButton: some View {
        ClButton(mine ? "In My stickers" : "Add to My stickers", enabled: !mine && !busy, loading: busy, icon: mine ? nil : .plus) {
            busy = true
            Task {
                let r = await Core.shared.engine.saveToMyStickers(source: sticker.source, id: sticker.id, serverId: sticker.serverId, name: sticker.name)
                note = r.message; if r.saved { mine = true }
                Toasts.show(r.message); busy = false
            }
        }
    }

    private var closeButton: some View { ClButton("Close", variant: .ghost) { onClose() } }
}

// ── the picker tab ────────────────────────────────────────────────────────────────────────

/// The sticker picker (desktop `StickerPicker`): Recent, this server, My stickers, then every other server you are in; search by name,
/// description or tag; "Add" puts a picture in My stickers; one tap sends. Loading, error with Retry, empty, and a quiet line on a Cipherline
/// server that has no server stickers yet (My stickers still work: they live on this phone).
struct StickersTab: View {
    var serverId: String?
    let onPick: (StickerTileFfi) -> Void
    @State private var query = ""
    @State private var listVersion = 0
    @State private var loading = false
    @State private var error: String?
    @State private var photo: PhotosPickerItem?
    @State private var pending: Data?
    @State private var pickError = ""
    @State private var fullNotice: String?
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let _ = listVersion
        let sections = engine.stickerSections(query: query, serverId: serverId)
        let available = engine.stickersAvailable()
        let full = engine.myStickers().count >= Stickers.libraryMax
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                HStack(spacing: 8) {
                    ClIconView(icon: .search, size: 16, color: Cl.Colors.muted)
                    TextField("Search stickers", text: Binding(get: { query }, set: { query = String($0.prefix(64)) }))
                        .font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume).accessibilityLabel("Search stickers")
                }
                .padding(.horizontal, 12).padding(.vertical, 10)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                if full {
                    Button { fullNotice = "My stickers is full (\(Stickers.libraryMax)). Remove one to add another." } label: { addLabel(dim: true) }.buttonStyle(.plain)
                } else {
                    PhotosPicker(selection: $photo, matching: .images) { addLabel(dim: false) }
                }
            }
            .padding(.horizontal, 12).padding(.top, 10).padding(.bottom, 6)
            if !pickError.isEmpty { ClText(pickError, Cl.Roles.bodySm, tone: .careful).padding(.horizontal, 16).padding(.bottom, 4).frame(maxWidth: .infinity, alignment: .leading) }
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 4), spacing: 6) {
                    ForEach(sections, id: \.id) { sec in ClTracked {
                        Section {
                            // Unique per SECTION: the same sticker is in Recent and in My stickers, and a lazy grid drops a tile whose id repeats.
                            ForEach(sec.tiles.map { KeyedTile(key: "\(sec.id)/\($0.kind)/\($0.id)", tile: $0) }, id: \.key) { k in
                                let t = k.tile
                                Button { onPick(t) } label: {
                                    StickerImageView(source: t.kind, id: t.id, serverId: t.serverId, name: t.name, glyph: 28).aspectRatio(1, contentMode: .fit).padding(2)
                                }
                                .buttonStyle(.plain).accessibilityElement(children: .ignore).accessibilityLabel("Send sticker \(t.hint)").accessibilityAddTraits(.isButton)
                            }
                        } header: {
                            VStack(alignment: .leading, spacing: 6) {
                                ClText(sec.title, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                                if sec.tiles.isEmpty, let empty = sec.empty {
                                    ClText(empty, Cl.Roles.caption, tone: .tertiary)
                                    if sec.id == "mine" && !full {
                                        PhotosPicker(selection: $photo, matching: .images) { ClText("Add a sticker", Cl.Roles.bodyStrong, tone: .accent) }
                                    }
                                }
                            }
                            .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10).padding(.leading, 4)
                        }
                    } }
                }
                .padding(.horizontal, 8)
                if loading && Stickers.allLoadedAt == nil { ClText("Loading server stickers…", Cl.Roles.caption, tone: .tertiary).padding(12) }
                if let error {
                    VStack(spacing: 6) {
                        ClText(error, Cl.Roles.bodySm, tone: .careful)
                        ClButton("Retry", variant: .ghost, size: .sm, icon: .refresh) { Task { await load() } }
                    }.padding(12)
                }
                if !available && error == nil { ClText(engine.stickerUnavailableMessage(), Cl.Roles.caption, tone: .tertiary).padding(12) }
                if !query.trimmingCharacters(in: .whitespaces).isEmpty && sections.isEmpty && !loading {
                    ClText("No stickers match “\(query.trimmingCharacters(in: .whitespaces))”.", Cl.Roles.body, tone: .tertiary).frame(maxWidth: .infinity).padding(24)
                }
            }
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .task { if Stickers.allLoadedAt.map({ Date().timeIntervalSince($0) > 60 }) ?? true { await load() } }
        .onReceive(Core.shared.events) { e in if case .ownDataChanged = e { listVersion += 1 } }
        .onChange(of: photo) { item in
            guard let item else { return }
            photo = nil; pickError = ""
            Task {
                guard let d = try? await item.loadTransferable(type: Data.self) else { pickError = "Pick a picture: PNG, JPG, GIF, WebP or similar."; return }
                if d.count > Stickers.inputMaxBytes { pickError = "That file is bigger than 25 MB."; return }
                pending = d
            }
        }
        .sheet(isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } })) { ClPopupHost {
            if let d = pending { AddStickerSheet(source: d, suggested: "sticker", onClose: { pending = nil }) { _ in pending = nil; listVersion += 1 } }
        } }
        .alert("Stickers", isPresented: Binding(get: { fullNotice != nil }, set: { if !$0 { fullNotice = nil } })) { Button("OK", role: .cancel) { fullNotice = nil } } message: { Text(fullNotice ?? "") }
    }

    private func addLabel(dim: Bool) -> some View {
        HStack(spacing: 4) { ClIconView(icon: .plus, size: 14, color: dim ? Cl.Colors.faint : Cl.Colors.lume); ClText("Add", Cl.Roles.bodyStrong, tone: dim ? .tertiary : .accent) }
            .padding(.horizontal, 12).padding(.vertical, 10)
            .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
            .accessibilityLabel("Add a sticker to My stickers")
    }

    private func load() async {
        loading = true; error = nil
        do { try await engine.refreshAllStickers(); Stickers.allLoadedAt = Date() } catch { self.error = errorText(error) }
        loading = false; listVersion += 1
    }
}

private struct KeyedTile { let key: String; let tile: StickerTileFfi }

/// Desktop `AddStickerDialog`: preview, name, Add sticker. Shrunk to fit 320 px on this phone (never cropped).
struct AddStickerSheet: View {
    let source: Data
    let suggested: String
    let onClose: () -> Void
    let onAdded: (MyStickerFfi) -> Void
    @State private var name = ""
    @State private var result: Result<PersonalEmojis.Processed, Error>?
    @State private var saving = false
    @State private var error = ""
    @State private var library: [MyStickerFfi] = []

    var body: some View {
        let ready = try? result?.get()
        let nameProblem: String? = !PersonalEmojis.isValidName(name) ? "Names are 2 to 32 characters: lowercase letters, numbers and underscores."
            : library.contains(where: { $0.name == name }) ? "You already have a sticker with that name." : nil
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ClText("Add a sticker", Cl.Roles.modalTitle)
                ClText("Shrunk to fit 320 px on this phone, nothing cropped. Metadata is removed.", Cl.Roles.bodySm, tone: .secondary)
                ZStack {
                    RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.surface)
                    if let ready, let img = PersonalEmojis.animated(ready.bytes) ?? UIImage(data: ready.bytes) {
                        if img.images != nil { AnimatedImage(image: img).scaledToFit().frame(width: 144, height: 144) } else { Image(uiImage: img).resizable().scaledToFit().frame(width: 144, height: 144) }
                    } else if result == nil { ClText("Working on it...", Cl.Roles.caption, tone: .tertiary) }
                }
                .frame(maxWidth: .infinity).frame(height: 160)
                if case let .failure(e)? = result { ClText(errorText(e), Cl.Roles.bodySm, tone: .careful) }
                if ready?.framesLost == true { ClText("This picture is animated, but this phone could not keep its frames, so only the first one was kept.", Cl.Roles.caption, tone: .tertiary) }
                ClInput(text: Binding(get: { name }, set: { name = PersonalEmojis.sanitizeName($0); error = "" }), label: "Name", error: nameProblem ?? (error.isEmpty ? nil : error))
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, enabled: !saving, action: onClose)
                    ClButton("Add sticker", enabled: ready != nil && nameProblem == nil && !saving, loading: saving) {
                        guard let ready else { return }
                        saving = true
                        do { onAdded(try Core.shared.engine.addMySticker(name: name, bytes: ready.bytes)) } catch { self.error = errorText(error) }
                        saving = false
                    }
                }
            }
            .padding(20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .onAppear { library = Core.shared.engine.myStickers(); if name.isEmpty { name = suggested } }
        .task {
            let src = source
            result = await Task.detached { Result { try Stickers.process(src) } }.value
        }
    }
}

// ── Settings → Activity & Style → My stickers ─────────────────────────────────────────────

/// Desktop "My stickers" card: up to 100, add (one or several pictures), rename, reorder, remove.
struct MyStickersCard: View {
    @State private var entries: [MyStickerFfi] = []
    @State private var selectedId: String?
    @State private var renaming: String?
    @State private var renameValue = ""
    @State private var actionError = ""
    @State private var pickError = ""
    @State private var photos: [PhotosPickerItem] = []
    @State private var bulk: [Data]?
    @State private var pending: Data?
    @State private var confirmDelete: String?
    @State private var expanded = false
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let full = entries.count >= Stickers.libraryMax
        SdCard(title: "My stickers", footer: entries.isEmpty ? nil : "\(entries.count) of \(Stickers.libraryMax)") {
            ClText("Up to \(Stickers.libraryMax). Send one in any chat from the sticker tab of the emoji picker. They sync to your other devices, encrypted. Pick several pictures at once to add them in one go.", Cl.Roles.caption, tone: .tertiary).padding(.bottom, 10)
            PhotosPicker(selection: $photos, matching: .images) {
                HStack(spacing: 6) {
                    ClIconView(icon: .stickerGlyph, size: 14, color: Cl.Colors.lume)
                    ClText("Add sticker", Cl.Roles.bodyStrong, tone: full ? .tertiary : .accent)
                }
                .padding(.horizontal, 14).padding(.vertical, 8)
                .background(Cl.Colors.surface, in: Capsule())
                .overlay(Capsule().strokeBorder(Cl.Colors.lume.opacity(full ? 0.1 : 0.4), lineWidth: 1))
            }
            .disabled(full).accessibilityLabel("Add sticker")
            if full { ClText("Full. Remove a sticker to add another.", Cl.Roles.caption, tone: .tertiary).padding(.top, 6) }
            if !pickError.isEmpty { ClText(pickError, Cl.Roles.bodySm, tone: .careful).padding(.top, 6) }
            if entries.isEmpty {
                ClText("No stickers yet. Add a picture, or open a sticker someone sent and choose Add to My stickers.", Cl.Roles.bodySm, tone: .tertiary)
                    .frame(maxWidth: .infinity).multilineTextAlignment(.center).padding(.vertical, 20)
            } else {
                let shown = expanded || entries.count <= 8 ? entries : Array(entries.prefix(8))
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 84), spacing: 8)], spacing: 8) {
                    ForEach(Array(shown.enumerated()), id: \.element.id) { i, e in ClTracked {
                        let sel = e.id == selectedId
                        Button { selectedId = sel ? nil : e.id; renaming = nil; actionError = "" } label: {
                            VStack(spacing: 4) {
                                StickerImageView(source: "personal", id: e.id, serverId: nil, name: e.name, glyph: 28).frame(width: 72, height: 72)
                                ClText(e.name, Cl.Roles.caption, tone: .tertiary, lines: 1)
                            }
                            .frame(maxWidth: .infinity).padding(.vertical, 8).padding(.horizontal, 4)
                            .background(sel ? Cl.Colors.lume.opacity(0.1) : Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(sel ? Cl.Colors.lume : Color.clear, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                        .accessibilityElement(children: .ignore)
                        .accessibilityLabel("Sticker \(e.name)\(e.animated ? ", animated" : ""), position \(i + 1) of \(entries.count)")
                        .accessibilityAddTraits(.isButton)
                    }}
                }
                .padding(.top, 12)
                if entries.count > 8 { ClButton(expanded ? "Show less" : "Show all", variant: .link, size: .sm) { expanded.toggle() }.padding(.top, 6) }
                if let s = entries.first(where: { $0.id == selectedId }) { actions(s) }
            }
        }
        .onAppear(perform: refresh)
        .onReceive(Core.shared.events) { e in if case .ownDataChanged = e { refresh() } }
        .onChange(of: photos) { items in
            guard !items.isEmpty else { return }
            photos = []; pickError = ""
            Task {
                var datas: [Data] = []
                for it in items { if let d = try? await it.loadTransferable(type: Data.self) { datas.append(d) } }
                guard !datas.isEmpty else { pickError = "Pick a picture: PNG, JPG, GIF, WebP or similar."; return }
                if datas.count > 1 {
                    let plan = bulkEmojiPlan(picked: UInt32(datas.count), remaining: UInt32(max(0, Stickers.libraryMax - entries.count)), server: false)
                    pickError = (plan.message ?? "").replacingOccurrences(of: "emojis", with: "stickers").replacingOccurrences(of: "emoji", with: "sticker")
                    if plan.accept > 0 { bulk = Array(datas.prefix(Int(plan.accept))) }
                    return
                }
                if datas[0].count > Stickers.inputMaxBytes { pickError = "That file is bigger than 25 MB."; return }
                pending = datas[0]
            }
        }
        .sheet(isPresented: Binding(get: { bulk != nil }, set: { if !$0 { bulk = nil } })) { ClPopupHost {
            if let pics = bulk {
                BulkEmojiSheet(
                    pictures: pics, existingNames: entries.map { $0.name }, sanitize: { PersonalEmojis.sanitizeName($0) },
                    prepare: { d in try Stickers.process(d).bytes },
                    commit: { n, b in _ = try engine.addMySticker(name: n, bytes: b) },
                    onClose: { _ in bulk = nil; refresh() }, noun: "sticker")
            }
        } }
        .sheet(isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } })) { ClPopupHost {
            if let d = pending { AddStickerSheet(source: d, suggested: "sticker", onClose: { pending = nil }) { added in pending = nil; selectedId = added.id; refresh() } }
        } }
        .alert("Remove this sticker?", isPresented: Binding(get: { confirmDelete != nil }, set: { if !$0 { confirmDelete = nil } }), presenting: confirmDelete) { id in
            Button("Cancel", role: .cancel) { confirmDelete = nil }
            Button("Remove", role: .destructive) {
                do { try engine.removeMySticker(id: id) } catch { actionError = errorText(error) }
                confirmDelete = nil; selectedId = nil; refresh()
            }
        } message: { _ in
            Text("It disappears from your picker and your other devices. Messages that already used it keep showing it for the people who got them.")
        }
    }

    @ViewBuilder private func actions(_ s: MyStickerFfi) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if renaming == s.id {
                ClInput(text: Binding(get: { renameValue }, set: { renameValue = PersonalEmojis.sanitizeName($0); actionError = "" }), label: "Sticker name",
                        error: PersonalEmojis.isValidName(renameValue) ? nil : "Names are 2 to 32 characters: lowercase letters, numbers and underscores.")
                HStack(spacing: 8) {
                    ClButton("Save", size: .sm, enabled: PersonalEmojis.isValidName(renameValue)) {
                        do { try engine.renameMySticker(id: s.id, name: renameValue); renaming = nil; refresh() } catch { actionError = errorText(error) }
                    }
                    ClButton("Cancel", variant: .ghost, size: .sm) { renaming = nil; actionError = "" }
                }
            } else {
                ClText("\(s.name)\(s.animated ? " (animated)" : "")", Cl.Roles.body, lines: 1)
                let idx = entries.firstIndex(where: { $0.id == s.id }) ?? 0
                HStack(spacing: 8) {
                    ClButton("Rename", variant: .ghost, size: .sm, icon: .edit) { renaming = s.id; renameValue = s.name; actionError = "" }
                    ClButton("Earlier", variant: .ghost, size: .sm, enabled: idx > 0) { try? engine.moveMySticker(id: s.id, toIndex: UInt32(idx - 1)); refresh() }
                    ClButton("Later", variant: .ghost, size: .sm, enabled: idx < entries.count - 1) { try? engine.moveMySticker(id: s.id, toIndex: UInt32(idx + 1)); refresh() }
                }
                ClButton("Remove", variant: .danger, size: .sm, icon: .trash) { confirmDelete = s.id }
            }
            if !actionError.isEmpty { ClText(actionError, Cl.Roles.bodySm, tone: .careful) }
        }
        .padding(.top, 12)
    }

    private func refresh() { entries = engine.myStickers() }
}

// ── Server settings → Stickers ────────────────────────────────────────────────────────────

/// Desktop `ServerStickersTab`: upload one sticker with a name, description and tags (or several at once), edit, delete, count and server
/// storage. Same permission as Emojis (the tab shows only to people who may manage them; the server enforces). A server without sticker routes
/// says so quietly.
struct ServerStickersTab: View {
    let serverId: String
    @State private var version = 0
    @State private var loaded = false
    @State private var canManage = false
    @State private var quota: StickerQuotaFfi?
    @State private var photos: [PhotosPickerItem] = []
    @State private var pending: Data?
    @State private var name = ""
    @State private var descriptionText = ""
    @State private var tags = ""
    @State private var uploading = false
    @State private var editing: String?
    @State private var confirmDelete: ServerStickerFfi?
    @State private var bulk: [Data]?
    @State private var error: String?
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let _ = version
        let list = engine.serverStickers(serverId: serverId)
        let available = engine.stickersAvailable()
        let limits = stickerLimits()
        let maxServer = limits.count > 1 ? Int(limits[1]) : 250
        let tagState = stickerParseTags(raw: tags)
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                if !available {
                    ClText(engine.stickerUnavailableMessage(), Cl.Roles.body, tone: .tertiary).frame(maxWidth: .infinity).multilineTextAlignment(.center).padding(.vertical, 24)
                } else {
                    if canManage { uploadCard(list: list, maxServer: maxServer, tagState: tagState) }
                    if let error { ClText(error, Cl.Roles.bodySm, tone: .careful) }
                    if !loaded && list.isEmpty { ClText("Loading…", Cl.Roles.body, tone: .tertiary).padding(24).frame(maxWidth: .infinity) }
                    else if list.isEmpty { ClText("No stickers yet.", Cl.Roles.body, tone: .tertiary).frame(maxWidth: .infinity).padding(.vertical, 24) }
                    else { ForEach(list, id: \.stickerId) { s in ClTracked { row(s, tagState: tagState) } } }
                }
            }
            .padding(16)
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task {
            _ = try? await engine.refreshServerStickers(serverId: serverId)
            _ = try? await engine.srvAccessRefresh(serverId: serverId)
            canManage = engine.srvAccess(serverId: serverId).tabEmojis
            loaded = true; version += 1; await loadQuota()
        }
        .onReceive(Core.shared.events) { e in if case .ownDataChanged = e { version += 1 } }
        .onChange(of: photos) { items in
            guard !items.isEmpty else { return }
            photos = []
            Task {
                var datas: [Data] = []
                for it in items { if let d = try? await it.loadTransferable(type: Data.self) { datas.append(d) } }
                guard !datas.isEmpty else { error = "Pick a picture: PNG, JPG, GIF, WebP or similar."; return }
                let room = max(0, maxServerNow - engine.serverStickers(serverId: serverId).count)
                if datas.count > 1 {
                    let plan = bulkEmojiPlan(picked: UInt32(datas.count), remaining: UInt32(room), server: true)
                    error = plan.message?.replacingOccurrences(of: "custom emojis", with: "stickers").replacingOccurrences(of: "emojis", with: "stickers")
                    if plan.accept > 0 { bulk = Array(datas.prefix(Int(plan.accept))) }
                    return
                }
                if let p = srvEmojiCheck(bytes: datas[0], name: "sticker", taken: []) { error = p.replacingOccurrences(of: "An emoji", with: "A sticker"); return }
                error = nil; pending = datas[0]; name = "sticker"; descriptionText = ""; tags = ""
            }
        }
        .sheet(isPresented: Binding(get: { bulk != nil }, set: { if !$0 { bulk = nil } })) { ClPopupHost {
            if let pics = bulk {
                BulkEmojiSheet(
                    pictures: pics, existingNames: list.map { $0.name }, sanitize: { srvSanitizeEmojiName(raw: $0) },
                    prepare: { d in if let p = srvEmojiCheck(bytes: d, name: "sticker", taken: []) { throw BulkEmojiFailure(errorDescription: p.replacingOccurrences(of: "An emoji", with: "A sticker")) }; return d },
                    commit: { n, b in try await engine.stickerUpload(serverId: serverId, name: n, description: "", tags: [], bytes: cleanImageBytes(bytes: b)) },
                    onClose: { _ in bulk = nil; version += 1; Task { await loadQuota() } }, noun: "sticker")
            }
        } }
        .alert("Delete this sticker?", isPresented: Binding(get: { confirmDelete != nil }, set: { if !$0 { confirmDelete = nil } }), presenting: confirmDelete) { s in
            Button("Cancel", role: .cancel) { confirmDelete = nil }
            Button("Delete", role: .destructive) {
                confirmDelete = nil
                Task { do { try await engine.stickerDelete(serverId: serverId, stickerId: s.stickerId); version += 1; await loadQuota() } catch { self.error = errorText(error) } }
            }
        } message: { s in Text("“\(s.name)” is removed for everyone on this server. Messages that used it show a “not available” box.") }
    }

    private var maxServerNow: Int { let l = stickerLimits(); return l.count > 1 ? Int(l[1]) : 250 }

    @ViewBuilder private func uploadCard(list: [ServerStickerFfi], maxServer: Int, tagState: StickerTagsFfi) -> some View {
        let atLimit = list.count >= maxServer
        VStack(alignment: .leading, spacing: 8) {
            ClText("Add a sticker", Cl.Roles.rowTitle)
            ClText("JPG, PNG, WEBP or GIF (animated too), up to 5 MB. Shrunk to fit 320 px (never cropped) and stored under 512 KB. Stickers count toward server storage, like emojis. Pick several pictures at once to add them in one go.", Cl.Roles.caption, tone: .tertiary)
            PhotosPicker(selection: $photos, matching: .images) {
                HStack(spacing: 6) { ClIconView(icon: .upload, size: 14, color: Cl.Colors.lume); ClText("Upload", Cl.Roles.bodyStrong, tone: .accent) }
                    .padding(.horizontal, 14).padding(.vertical, 8).overlay(Capsule().strokeBorder(Cl.Colors.border, lineWidth: 1))
            }
            .disabled((quota?.full ?? false) || atLimit || uploading)
            if let q = quota { ClText(q.line, Cl.Roles.caption, tone: .secondary); if q.full { ClText(q.fullMessage, Cl.Roles.caption, tone: .careful) } }
            if atLimit { ClText("This server has reached the maximum of \(maxServer) stickers. Remove one to add another.", Cl.Roles.caption, tone: .careful) }
            if let p = pending {
                let nameProblem: String? = PersonalEmojis.isValidName(name) ? nil : "Names are 2 to 32 characters: lowercase letters, numbers and underscores."
                if let img = UIImage(data: p) { Image(uiImage: img).resizable().scaledToFit().frame(height: 96).frame(maxWidth: .infinity) }
                ClInput(text: Binding(get: { name }, set: { name = PersonalEmojis.sanitizeName($0) }), label: "Name", error: nameProblem)
                ClInput(text: Binding(get: { descriptionText }, set: { descriptionText = String($0.prefix(100)) }), label: "Description (optional)")
                ClInput(text: $tags, label: "Tags (optional)", error: !tagState.bad.isEmpty ? "Tags use letters, numbers and underscores only: \(tagState.bad.joined(separator: ", "))" : tagState.tags.count > 5 ? "Up to 5 tags." : nil)
                HStack(spacing: 8) {
                    ClButton(uploading ? "Uploading…" : "Add", size: .sm, enabled: !uploading && nameProblem == nil && tagState.bad.isEmpty && tagState.tags.count <= 5, loading: uploading) {
                        uploading = true; error = nil
                        Task {
                            do { try await engine.stickerUpload(serverId: serverId, name: name, description: descriptionText, tags: tagState.tags, bytes: cleanImageBytes(bytes: p)); pending = nil } catch { self.error = errorText(error) }
                            uploading = false; version += 1; await loadQuota()
                        }
                    }
                    ClButton("Cancel", variant: .ghost, size: .sm, enabled: !uploading) { pending = nil }
                }
            }
        }
        .padding(14).background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
    }

    @ViewBuilder private func row(_ s: ServerStickerFfi, tagState: StickerTagsFfi) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 12) {
                StickerImageView(source: "server", id: s.stickerId, serverId: serverId, name: s.name, glyph: 28).frame(width: 64, height: 64)
                VStack(alignment: .leading, spacing: 2) {
                    ClText(s.name, Cl.Roles.rowTitle, lines: 1)
                    if let d = s.description { ClText(d, Cl.Roles.caption, tone: .secondary, lines: 2) }
                    if !s.tags.isEmpty { ClText(s.tags.map { "#\($0)" }.joined(separator: "  "), Cl.Roles.caption, tone: .tertiary, lines: 1) }
                }
                Spacer(minLength: 0)
                if canManage && editing != s.stickerId {
                    ClButton(nil, variant: .ghost, size: .sm, icon: .edit, iconOnly: true, accessibilityLabel: "Edit \(s.name)") { editing = s.stickerId; name = s.name; descriptionText = s.description ?? ""; tags = s.tags.joined(separator: " ") }
                    ClButton(nil, variant: .ghost, size: .sm, icon: .trash, iconOnly: true, accessibilityLabel: "Delete \(s.name)") { confirmDelete = s }
                }
            }
            if editing == s.stickerId {
                ClInput(text: Binding(get: { name }, set: { name = PersonalEmojis.sanitizeName($0) }), label: "Name")
                ClInput(text: Binding(get: { descriptionText }, set: { descriptionText = String($0.prefix(100)) }), label: "Description")
                ClInput(text: $tags, label: "Tags", error: !tagState.bad.isEmpty ? "Tags use letters, numbers and underscores only: \(tagState.bad.joined(separator: ", "))" : nil)
                HStack(spacing: 8) {
                    ClButton("Save", size: .sm, enabled: PersonalEmojis.isValidName(name) && tagState.bad.isEmpty && tagState.tags.count <= 5) {
                        Task {
                            do { try await engine.stickerUpdate(serverId: serverId, stickerId: s.stickerId, name: name, description: descriptionText, tags: tagState.tags); editing = nil; error = nil; version += 1 }
                            catch { self.error = errorText(error) }
                        }
                    }
                    ClButton("Cancel", variant: .ghost, size: .sm) { editing = nil }
                }
            }
        }
        .padding(14).background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
    }

    private func loadQuota() async { quota = await engine.stickerQuota(serverId: serverId) }
}
