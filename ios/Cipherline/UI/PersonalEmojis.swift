import PhotosUI
import SwiftUI
import UIKit

/// My Emojis (desktop `utils/personalEmoji/*`, `PersonalEmoji.tsx`, `PersonalizePane.tsx`'s
/// MyEmojisCard, `AddEmojiDialog.tsx`). The core owns the library, sync and the wire format; this
/// file draws images, the settings card and the add sheet, and shrinks pictures on the phone.
enum PersonalEmojis {
    static let libraryMax = 100
    static let maxBytes = 256 * 1024
    static let inputMaxBytes = 25 * 1024 * 1024
    static let staticTarget = 16 * 1024
    private static let cache = NSCache<NSString, NSData>()

    /// Ids are content hashes, so a cached image is never stale.
    static func bytes(_ id: String) -> Data? {
        if let d = cache.object(forKey: id as NSString) { return d as Data }
        guard let img = Core.shared.engine.personalEmojiImage(id: id) else { return nil }
        cache.setObject(img.bytes as NSData, forKey: id as NSString)
        return img.bytes
    }

    /// A still (first frame) scaled to `side` points, for inline text.
    static func still(_ id: String, side: CGFloat) -> UIImage? {
        guard let d = bytes(id), let img = ImageGuard.image(d) else { return nil }
        let r = UIGraphicsImageRenderer(size: CGSize(width: side, height: side))
        return r.image { _ in
            let s = min(side / img.size.width, side / img.size.height)
            let w = img.size.width * s, h = img.size.height * s
            img.draw(in: CGRect(x: (side - w) / 2, y: (side - h) / 2, width: w, height: h))
        }
    }

    /// An animated GIF/WebP as frames (first frame only when it is a still).
    static func image(_ id: String) -> UIImage? {
        guard let d = bytes(id) else { return nil }
        return animated(d) ?? ImageGuard.image(d)
    }

    /// gif-freeze: an emoji / sticker / role icon is small, but the file is a PEER's: the old loop decoded up to 300 frames at the file's own size
    /// (4 MP x 300 = 4.8 GB). Now `GifGuard` plans it from the header and the core's decoder keeps the frames inside 8 MB (shrunk / thinned).
    static func animated(_ d: Data) -> UIImage? {
        BoundedGif.animatedImage(d, maxPx: 320, budget: 8 * 1024 * 1024).animated
    }

    /// `<:name:id>` → (name, id).
    static func parseToken(_ s: String) -> (String, String)? {
        guard s.hasPrefix("<:"), s.hasSuffix(">") else { return nil }
        let body = s.dropFirst(2).dropLast()
        guard let i = body.firstIndex(of: ":"), i != body.startIndex else { return nil }
        return (String(body[..<i]), String(body[body.index(after: i)...]))
    }

    /// A picked emoji as composer text: a My Emoji is typed as `:name:` (it goes out as its token).
    static func composerInsert(_ picked: String) -> String {
        if let (name, _) = parseToken(picked) { return ":\(name): " }
        return picked
    }

    /// Desktop `sanitizeEmojiNameInput`: lowercase letters, numbers and underscores, ≤ 32.
    static func sanitizeName(_ raw: String) -> String {
        String(raw.lowercased().map { $0 == " " || $0 == "-" ? "_" : $0 }.filter { ("a"..."z").contains($0) || ("0"..."9").contains($0) || $0 == "_" }.prefix(32))
    }

    static func isValidName(_ n: String) -> Bool { (2...32).contains(n.count) && sanitizeName(n) == n }

    /// Desktop `suggestEmojiName`.
    static func suggestName(_ raw: String) -> String {
        var n = raw.lowercased()
        if let r = n.range(of: "\\.[a-z0-9]{1,5}$", options: .regularExpression) { n.removeSubrange(r) }
        n = n.replacingOccurrences(of: "[^a-z0-9_]+", with: "_", options: .regularExpression).trimmingCharacters(in: CharacterSet(charactersIn: "_"))
        if n.count > 32 { n = String(String(n.prefix(32)).trimmingCharacters(in: CharacterSet(charactersIn: "_"))) }
        if n.count < 2 { n = String((n + "_emoji").prefix(32)) }
        return n
    }

    struct Processed { let bytes: Data; let animated: Bool; let framesLost: Bool }

    /// Shrink a picture to a square emoji, about 128 px. iOS has no WebP encoder: a still is PNG
    /// when that fits 16 KB, else JPEG at desktop's quality steps and sides (re-encoding drops all
    /// metadata). An animated GIF/WebP that already fits 256 KB is kept as it is (no animation
    /// encoder here); a bigger one keeps only its first frame.
    static func process(_ src: Data, crop: Bool) throws -> Processed {
        struct Failure: LocalizedError { let errorDescription: String? }
        if src.count > inputMaxBytes { throw Failure(errorDescription: "That file is bigger than 25 MB.") }
        let isAnimated = (CGImageSourceCreateWithData(src as CFData, nil).map { CGImageSourceGetCount($0) } ?? 0) > 1
        if isAnimated && src.count <= maxBytes { return Processed(bytes: src, animated: true, framesLost: false) }
        guard let source = CGImageSourceCreateWithData(src as CFData, nil),
              let cg = CGImageSourceCreateThumbnailAtIndex(source, 0, [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true, kCGImageSourceThumbnailMaxPixelSize: 1024] as CFDictionary)
        else { throw Failure(errorDescription: "Something went wrong processing that picture.") }
        let img = UIImage(cgImage: cg)
        var best: Data?
        for side in [128, 112, 96, 80, 64] {
            let sq = square(img, side: CGFloat(side), crop: crop)
            if let png = sq.pngData() {
                if best == nil || png.count < best!.count { best = png }
                if png.count <= staticTarget { return Processed(bytes: png, animated: false, framesLost: isAnimated) }
            }
            for q in [0.92, 0.82, 0.7, 0.55] {
                guard let j = sq.jpegData(compressionQuality: q) else { continue }
                if best == nil || j.count < best!.count { best = j }
                if j.count <= staticTarget { return Processed(bytes: j, animated: false, framesLost: isAnimated) }
            }
        }
        guard let b = best, b.count <= maxBytes else { throw Failure(errorDescription: "That picture is too big to shrink into an emoji.") }
        return Processed(bytes: b, animated: false, framesLost: isAnimated)
    }

    private static func square(_ img: UIImage, side: CGFloat, crop: Bool) -> UIImage {
        let fmt = UIGraphicsImageRendererFormat(); fmt.scale = 1; fmt.opaque = false
        return UIGraphicsImageRenderer(size: CGSize(width: side, height: side), format: fmt).image { _ in
            let w = img.size.width, h = img.size.height
            let s = crop ? side / min(w, h) : side / max(w, h)
            img.draw(in: CGRect(x: (side - w * s) / 2, y: (side - h * s) / 2, width: w * s, height: h * s))
        }
    }
}

/// One personal emoji by id (desktop `PersonalEmojiImage`): its image, a quiet placeholder while
/// it loads, and a labelled "unavailable" glyph when this device never got it.
struct PersonalEmojiImage: View {
    let id: String
    let name: String
    let size: CGFloat
    @ClReduceMotion private var reduce
    @Environment(\.clIsland) private var island   // a status emoji on a profile card (dark island) paints Dark
    @State private var image: UIImage?
    @State private var loaded = false
    @State private var version = 0
    var body: some View {
        let T = ClTheme.here(island: island).tokens
        Group {
            if let image {
                if reduce || image.images == nil {
                    Image(uiImage: image.images?.first ?? image).resizable().scaledToFit()
                } else {
                    AnimatedImage(image: image)
                }
            } else if !loaded {
                RoundedRectangle(cornerRadius: size / 5).fill(T.colorsSurface)
            } else {
                RoundedRectangle(cornerRadius: size / 5).fill(T.colorsSurface)
                    .overlay(RoundedRectangle(cornerRadius: size / 5).strokeBorder(T.colorsBorder, lineWidth: 1))
                    .overlay(ClIconView(icon: .emojiMine, size: size * 0.6, color: T.colorsFaint))
                    .accessibilityLabel(":\(name):, emoji unavailable")
            }
        }
        .frame(width: size, height: size)
        .accessibilityLabel(":\(name):")
        .task(id: "\(id)#\(version)") {
            let id = id
            image = await Task.detached { PersonalEmojis.image(id) }.value
            loaded = true
        }
        .onReceive(Core.shared.events) { e in
            if image == nil, case .ownDataChanged = e { version += 1 }
            if image == nil, case .messagesChanged = e { version += 1 }
        }
    }
}

/// A reaction key or picked emoji: a standard glyph as text, a `<:name:id>` token as its image.
struct EmojiGlyph: View {
    let emoji: String
    let size: CGFloat
    @Environment(\.emojiServerId) private var serverId
    var body: some View {
        if let (name, id) = PersonalEmojis.parseToken(emoji) {
            // `p_…` = a personal emoji; anything else is a server emoji of the open channel's server.
            if id.hasPrefix("p_") { PersonalEmojiImage(id: id, name: name, size: size).contextMenu { SaveEmojiButton(id: id, serverId: nil, name: name) } }
            else { ServerEmojiImage(serverId: serverId, id: id, name: name, size: size, saveable: true) }
        }
        else { Text(emoji).font(.system(size: size * 0.85)) }
    }
}

// ── Settings → Activity & Style → My Emojis ─────────────────────────────────────────────────

/// Desktop MyEmojisCard: up to 100, add from a picture, rename, reorder, remove.
struct MyEmojisCard: View {
    @State private var entries: [MyEmojiFfi] = []
    @State private var selectedId: String?
    @State private var renaming: String?
    @State private var renameValue = ""
    @State private var actionError = ""
    @State private var pickError = ""
    @State private var photos: [PhotosPickerItem] = []
    @State private var bulk: [Data]?
    @State private var pending: Data?
    @State private var pendingName = "emoji"
    @State private var confirmDelete: String?
    @State private var expanded = false
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let full = entries.count >= PersonalEmojis.libraryMax
        SdCard(title: "My Emojis", footer: entries.isEmpty ? nil : "\(entries.count) of \(PersonalEmojis.libraryMax)") {
            ClText("Up to \(PersonalEmojis.libraryMax), usable in every chat and as reactions. They sync to your other devices, encrypted. Pick several pictures at once to add them in one go.", Cl.Roles.caption, tone: .tertiary).padding(.bottom, 10)
            PhotosPicker(selection: $photos, matching: .images) {
                HStack(spacing: 6) {
                    ClIconView(icon: .emojiMine, size: 14, color: Cl.Colors.lume)
                    ClText("Add emoji", Cl.Roles.bodyStrong, tone: full ? .tertiary : .accent)
                }
                .padding(.horizontal, 14).padding(.vertical, 8)
                .background(Cl.Colors.surface, in: Capsule())
                .overlay(Capsule().strokeBorder(Cl.Colors.lume.opacity(full ? 0.1 : 0.4), lineWidth: 1))
            }
            .disabled(full).accessibilityLabel("Add emoji")
            if full { ClText("Full. Remove an emoji to add another.", Cl.Roles.caption, tone: .tertiary).padding(.top, 6) }
            if !pickError.isEmpty { ClText(pickError, Cl.Roles.bodySm, tone: .careful).padding(.top, 6) }
            if entries.isEmpty {
                ClText("No emojis yet. Add a picture and it is ready to use everywhere.", Cl.Roles.bodySm, tone: .tertiary)
                    .frame(maxWidth: .infinity).multilineTextAlignment(.center).padding(.vertical, 20)
            } else {
                let shown = expanded || entries.count <= 8 ? entries : Array(entries.prefix(8))
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 72), spacing: 8)], spacing: 8) {
                    ForEach(Array(shown.enumerated()), id: \.element.id) { i, e in ClTracked {
                        let sel = e.id == selectedId
                        Button { selectedId = sel ? nil : e.id; renaming = nil; actionError = "" } label: {
                            VStack(spacing: 4) {
                                PersonalEmojiImage(id: e.id, name: e.name, size: 40)
                                ClText(":\(e.name):", Cl.Roles.caption, tone: .tertiary, lines: 1)
                            }
                            .frame(maxWidth: .infinity).padding(.vertical, 8).padding(.horizontal, 4)
                            .background(sel ? Cl.Colors.lume.opacity(0.1) : Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 12))
                            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(sel ? Cl.Colors.lume : Color.clear, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel(":\(e.name):\(e.animated ? ", animated" : ""), position \(i + 1) of \(entries.count)")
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
                    // Bulk: as many as the library has room for (100), the same per-picture rules as a single add.
                    let plan = bulkEmojiPlan(picked: UInt32(datas.count), remaining: UInt32(max(0, PersonalEmojis.libraryMax - entries.count)), server: false)
                    pickError = plan.message ?? ""
                    if plan.accept > 0 { bulk = Array(datas.prefix(Int(plan.accept))) }
                    return
                }
                let d = datas[0]
                if d.count > PersonalEmojis.inputMaxBytes { pickError = "That file is bigger than 25 MB."; return }
                pendingName = "emoji" // a photo-library pick has no file name
                pending = d
            }
        }
        .sheet(isPresented: Binding(get: { bulk != nil }, set: { if !$0 { bulk = nil } })) { ClPopupHost {
            if let pics = bulk {
                BulkEmojiSheet(
                    pictures: pics, existingNames: entries.map { $0.name }, sanitize: { PersonalEmojis.sanitizeName($0) },
                    prepare: { d in try PersonalEmojis.process(d, crop: true).bytes },
                    commit: { n, b in _ = try engine.addMyEmoji(name: n, bytes: b) },
                    onClose: { _ in bulk = nil; refresh() })
            }
        } }
        .sheet(isPresented: Binding(get: { pending != nil }, set: { if !$0 { pending = nil } })) { ClPopupHost {
            if let d = pending {
                AddEmojiSheet(source: d, suggested: pendingName, library: entries, onClose: { pending = nil }) { added in
                    pending = nil; selectedId = added.id; refresh()
                }
            }
        } }
        .alert("Remove this emoji?", isPresented: Binding(get: { confirmDelete != nil }, set: { if !$0 { confirmDelete = nil } }), presenting: confirmDelete) { id in
            Button("Cancel", role: .cancel) { confirmDelete = nil }
            Button("Remove", role: .destructive) {
                do { try engine.removeMyEmoji(id: id) } catch { actionError = errorText(error) }
                confirmDelete = nil; selectedId = nil; refresh()
            }
        } message: { _ in
            Text("It disappears from your picker and your other devices. Messages that already used it keep showing it for the people who got them.")
        }
    }

    @ViewBuilder private func actions(_ s: MyEmojiFfi) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if renaming == s.id {
                ClInput(text: Binding(get: { renameValue }, set: { renameValue = PersonalEmojis.sanitizeName($0); actionError = "" }), label: "Emoji name",
                        error: PersonalEmojis.isValidName(renameValue) ? nil : "Names are 2 to 32 characters: lowercase letters, numbers and underscores.")
                HStack(spacing: 8) {
                    ClButton("Save", size: .sm, enabled: PersonalEmojis.isValidName(renameValue)) {
                        do { try engine.renameMyEmoji(id: s.id, name: renameValue); renaming = nil; refresh() } catch { actionError = errorText(error) }
                    }
                    ClButton("Cancel", variant: .ghost, size: .sm) { renaming = nil; actionError = "" }
                }
            } else {
                ClText(":\(s.name):\(s.animated ? " (animated)" : "")", Cl.Roles.body, lines: 1)
                let idx = entries.firstIndex(where: { $0.id == s.id }) ?? 0
                HStack(spacing: 8) {
                    ClButton("Rename", variant: .ghost, size: .sm, icon: .edit) { renaming = s.id; renameValue = s.name; actionError = "" }
                    ClButton("Earlier", variant: .ghost, size: .sm, enabled: idx > 0) { try? engine.moveMyEmoji(id: s.id, toIndex: UInt32(idx - 1)); refresh() }
                    ClButton("Later", variant: .ghost, size: .sm, enabled: idx < entries.count - 1) { try? engine.moveMyEmoji(id: s.id, toIndex: UInt32(idx + 1)); refresh() }
                }
                ClButton("Remove", variant: .danger, size: .sm, icon: .trash) { confirmDelete = s.id }
            }
            if !actionError.isEmpty { ClText(actionError, Cl.Roles.bodySm, tone: .careful) }
        }
        .padding(.top, 12)
    }

    private func refresh() { entries = engine.myEmojis() }
}

/// Desktop AddEmojiDialog: preview, Crop to square / Fit whole picture, name, Add emoji.
struct AddEmojiSheet: View {
    let source: Data
    let suggested: String
    let library: [MyEmojiFfi]
    let onClose: () -> Void
    let onAdded: (MyEmojiFfi) -> Void
    @State private var crop = true
    @State private var name = ""
    @State private var result: Result<PersonalEmojis.Processed, Error>?
    @State private var saving = false
    @State private var error = ""

    var body: some View {
        let ready = try? result?.get()
        let nameProblem: String? = !PersonalEmojis.isValidName(name) ? "Names are 2 to 32 characters: lowercase letters, numbers and underscores."
            : library.contains(where: { $0.name == name }) ? "You already have an emoji with that name." : nil
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                ClText("Add an emoji", Cl.Roles.modalTitle)
                ClText("Shrunk to 128 px on this phone. Metadata is removed.", Cl.Roles.bodySm, tone: .secondary)
                HStack(spacing: 16) {
                    ZStack {
                        RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.surface)
                        if let ready, let img = PersonalEmojis.animated(ready.bytes) ?? UIImage(data: ready.bytes) {
                            if img.images != nil { AnimatedImage(image: img).frame(width: 88, height: 88) } else { Image(uiImage: img).resizable().scaledToFit().frame(width: 88, height: 88) }
                        } else if result == nil { ClText("Working on it...", Cl.Roles.caption, tone: .tertiary) }
                    }
                    .frame(width: 96, height: 96)
                    VStack(alignment: .leading, spacing: 6) {
                        ClText("In chat", Cl.Roles.caption, tone: .tertiary)
                        if let ready, let img = UIImage(data: ready.bytes) {
                            HStack(spacing: 6) { Image(uiImage: img).resizable().scaledToFit().frame(width: 22, height: 22); ClText("in a message", Cl.Roles.caption, tone: .tertiary) }
                            ClText(ready.animated ? "Animated" : "Still image", Cl.Roles.caption, tone: .tertiary)
                        }
                    }
                }
                if case let .failure(e)? = result { ClText(errorText(e), Cl.Roles.bodySm, tone: .careful) }
                if ready?.framesLost == true { ClText("This picture is animated, but this phone could not keep its frames, so only the first one was kept.", Cl.Roles.caption, tone: .tertiary) }
                if ready?.animated != true {
                    ClText("Shape", Cl.Roles.caption, tone: .tertiary)
                    HStack(spacing: 8) {
                        ForEach([(true, "Crop to square"), (false, "Fit whole picture")], id: \.0) { value, label in
                            let on = crop == value
                            Button { crop = value } label: {
                                ClText(label, Cl.Roles.bodySm, tone: on ? .accent : .secondary).padding(.horizontal, 12).padding(.vertical, 8)
                                    .background(on ? Cl.Colors.surface : Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 10))
                                    .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(on ? Cl.Colors.lume.opacity(0.4) : Cl.Colors.border, lineWidth: 1))
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                ClInput(text: Binding(get: { name }, set: { name = PersonalEmojis.sanitizeName($0); error = "" }), label: "Name", error: nameProblem ?? (error.isEmpty ? nil : error))
                HStack(spacing: 10) {
                    ClButton("Cancel", variant: .ghost, enabled: !saving, action: onClose)
                    ClButton("Add emoji", enabled: ready != nil && nameProblem == nil && !saving, loading: saving) {
                        guard let ready else { return }
                        saving = true
                        do { onAdded(try Core.shared.engine.addMyEmoji(name: name, bytes: ready.bytes)) } catch { self.error = errorText(error) }
                        saving = false
                    }
                }
            }
            .padding(20)
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .presentationDetents([.medium, .large])
        .onAppear { if name.isEmpty { name = suggested } }
        .task(id: crop) {
            result = nil
            let (src, c) = (source, crop)
            result = await Task.detached { Result { try PersonalEmojis.process(src, crop: c) } }.value
        }
    }
}
