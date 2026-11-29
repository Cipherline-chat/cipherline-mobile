import SwiftUI

private let categoryGlyph: [String: String] = [
    "frequent": "🕘", "mine": "⭐", "server": "🗄️", "people": "😀", "nature": "🐻", "foods": "🍔", "activity": "⚽",
    "places": "✈️", "objects": "💡", "symbols": "🔣", "flags": "🏳️",
]
private let skins = ["👋", "👋🏻", "👋🏼", "👋🏽", "👋🏾", "👋🏿"]

/// Desktop's emoji picker (emoji-mart, `set="native"`, 8 per line, search focused, skin tones by
/// the search box, categories on a bottom bar). `onPick(id, glyph)`.
struct EmojiPickerSheet: View {
    /// The open channel's server: its custom emojis get a "Server emojis" tab (nil in a DM).
    var serverId: String? = nil
    /// Emoji and GIFs share one picker (owner, 2026-11-12); reactions get emoji only.
    var onGif: ((KlipyGifFfi) -> Void)? = nil
    /// A saved GIF FILE picked on the GIF tab: (bytes, file name, mime) — sent as an attachment.
    var onGifFile: ((Data, String, String) -> Void)? = nil
    /// Stickers (desktop has their own composer button; a phone has one sheet, so they are a third tab): only where a sticker can be sent.
    var onSticker: ((StickerTileFfi) -> Void)? = nil
    /// The tab the sheet opens on (`emoji` | `gif` | `sticker`).
    var startTab = "emoji"
    let onPick: (String, String) -> Void
    @State private var mode = "emoji"
    @State private var skin = Int(Core.shared.engine.emojiSkin())
    @State private var query = ""
    @State private var skinsOpen = false
    @FocusState private var searchFocused: Bool
    @State private var listVersion = 0
    @State private var addMine = false
    @State private var addServer = false
    @State private var limitNotice: String?
    /// Whether to offer the server "Add" tile: desktop's emoji-management check (the Emojis tab); the server enforces anyway.
    private var canAddServer: Bool { serverId.map { engine.srvAccess(serverId: $0).tabEmojis } ?? false }
    private var engine: ClEngine { Core.shared.engine }

    var body: some View {
        let _ = listVersion
        let categories = engine.emojiCategoriesFor(serverId: serverId)
        let results = query.count >= 2 ? engine.emojiSearchFor(serverId: serverId, query: query, limit: 64) : nil
        VStack(spacing: 0) {
            let tabs: [(String, String)] = [("emoji", "Emoji")] + (onGif != nil ? [("gif", "GIFs")] : []) + (onSticker != nil ? [("sticker", "Stickers")] : [])
            if tabs.count > 1 {
                HStack(spacing: 4) {
                    ForEach(tabs, id: \.0) { id, label in
                        let on = mode == id
                        Button { mode = id } label: {
                            ClText(label, Cl.Roles.bodyStrong, tone: on ? .accent : .secondary).frame(maxWidth: .infinity).padding(.vertical, 8)
                                .background(on ? Cl.Colors.surface : Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 10))
                                .overlay(RoundedRectangle(cornerRadius: 10).stroke(on ? Cl.Colors.lume.opacity(0.4) : Cl.Colors.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain).accessibilityLabel("\(label) tab")
                    }
                }
                .padding(.horizontal, 12).padding(.top, 14)
                if mode == "gif", let onGif { GifTab(onSend: onGif, onSendFile: onGifFile).padding(.top, 8); Spacer(minLength: 0) }
                if mode == "sticker", let onSticker { StickersTab(serverId: serverId, onPick: onSticker).padding(.top, 8) }
            }
            if mode == "emoji" { emojiBody(categories: categories, results: results) }
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
        .onAppear { if startTab != "emoji" { mode = startTab } }
        // Pre-warm KLIPY trending (page 1 + its first previews) while the sheet slides up; a no-op unless GIF search is on.
        .task { if onGif != nil { try? await engine.klipyPrefetch() } }
        .task(id: serverId) { if let serverId { try? await engine.refreshServerEmojis(serverId: serverId) } }
        .onReceive(Core.shared.events) { e in if case .ownDataChanged = e { listVersion += 1 } }
        .modifier(EmojiAddFlow(serverId: nil, show: $addMine, onDone: { listVersion += 1 }))
        .modifier(EmojiAddFlow(serverId: serverId, show: $addServer, onDone: { listVersion += 1 }))
        .alert("Emojis", isPresented: Binding(get: { limitNotice != nil }, set: { if !$0 { limitNotice = nil } })) { Button("OK", role: .cancel) { limitNotice = nil } } message: { Text(limitNotice ?? "") }
    }

    @ViewBuilder private func emojiBody(categories: [EmojiCategoryFfi], results: [EmojiSuggestionFfi]?) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                HStack(spacing: 8) {
                    ClIconView(icon: .search, size: 16, color: Cl.Colors.muted)
                    TextField("Search", text: $query)
                        .font(.custom("Nunito-Regular", size: 15)).foregroundStyle(Cl.Colors.text).tint(Cl.Colors.lume)
                        .focused($searchFocused).accessibilityLabel("Search emoji")
                }
                .padding(.horizontal, 12).padding(.vertical, 10)
                .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).stroke(Cl.Colors.border, lineWidth: 1))
                Button { skinsOpen.toggle() } label: { Text(skins[skin]).font(.system(size: 20)).frame(width: 40, height: 40).background(Cl.Colors.surface, in: Circle()) }
                    .buttonStyle(.plain).accessibilityLabel("Skin tone")
            }
            .padding(.horizontal, 12).padding(.top, 14).padding(.bottom, 6)
            if skinsOpen {
                HStack {
                    ForEach(0..<6, id: \.self) { i in
                        Button { skin = i; engine.setEmojiSkin(skin: UInt32(i)); skinsOpen = false } label: {
                            Text(skins[i]).font(.system(size: 22)).frame(width: 40, height: 40)
                                .background(i == skin ? Cl.Colors.lume.opacity(0.2) : Cl.Colors.deep, in: Circle())
                        }
                        .buttonStyle(.plain).frame(maxWidth: .infinity).accessibilityLabel("Skin tone \(i)")
                    }
                }
                .padding(.horizontal, 12)
            }
            ScrollViewReader { proxy in
                ScrollView {
                    let cols = Array(repeating: GridItem(.flexible(), spacing: 4), count: 8)
                    LazyVGrid(columns: cols, spacing: 4) {
                        if let results {
                            if results.isEmpty { Section { } header: { ClText("No emoji found", Cl.Roles.body, tone: .tertiary).padding(24) } }
                            ForEach(results, id: \.id) { e in ClTracked { cell(e.id, e.native, e.name) { pick(e.id, pickValue(e.id, e.native, e.name)) } }}
                        } else {
                            ForEach(categories, id: \.id) { c in ClTracked {
                                Section {
                                    if c.id == "mine" || (c.id == "server" && canAddServer) {
                                        addTile(mine: c.id == "mine", count: c.emojis.count)
                                    }
                                    ForEach(c.emojis, id: \.id) { e in cell(e.id, e.native, e.name.isEmpty ? e.id : e.name) { pick(e.id, pickValue(e.id, e.native, e.name)) } }
                                } header: {
                                    VStack(alignment: .leading, spacing: 2) {
                                        ClText(c.label, Cl.Roles.sectionLabel, tone: .tertiary, uppercase: true)
                                        if c.id == "server" && c.emojis.isEmpty {
                                            ClText("No server emojis here yet", Cl.Roles.bodyStrong, tone: .secondary).padding(.top, 6)
                                            ClText("Emojis added to this server show up here.", Cl.Roles.caption, tone: .tertiary)
                                        }
                                        if c.id == "mine" && c.emojis.isEmpty {
                                            ClText("No emojis of your own yet", Cl.Roles.bodyStrong, tone: .secondary).padding(.top, 6)
                                            ClText("Tap + to add your own pictures.", Cl.Roles.caption, tone: .tertiary)
                                        }
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10).padding(.leading, 4).id(c.id)
                                }
                            }             }
                        }
                    }
                    .padding(.horizontal, 8)
                }
                if results == nil {
                    HStack {
                        ForEach(categories, id: \.id) { c in
                            Button { withAnimation { proxy.scrollTo(c.id, anchor: .top) } } label: { Text(categoryGlyph[c.id] ?? "•").font(.system(size: 18)).frame(maxWidth: .infinity, minHeight: 36) }
                                .buttonStyle(.plain).accessibilityLabel(c.label)
                        }
                    }
                    .padding(.horizontal, 8).padding(.vertical, 6)
                }
            }
        }
        .background(Cl.Colors.deep.ignoresSafeArea())
    }

    /// The "+" cell at the start of My Emojis / this server's section; dimmed with its limit message when full (desktop's disabled button).
    private func addTile(mine: Bool, count: Int) -> some View {
        let full = mine ? count >= PersonalEmojis.libraryMax : count >= 1000
        return Button {
            if full { limitNotice = mine ? "My Emojis is full (\(PersonalEmojis.libraryMax)). Remove one to add another." : "This server has reached its maximum of 1,000 custom emojis. Remove one you no longer use to add another." }
            else if mine { addMine = true } else { addServer = true }
        } label: {
            ClIconView(icon: .plus, size: 22, color: full ? Cl.Colors.faint : Cl.Colors.lume)
                .frame(maxWidth: .infinity, minHeight: 40)
                .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 8)).overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Cl.Colors.border, lineWidth: 1))
        }
        .buttonStyle(.plain).accessibilityLabel(mine ? "Add an emoji to My Emojis" : "Add an emoji to this server")
    }

    private func pick(_ id: String, _ glyph: String) { engine.recordEmojiUse(id: id); onPick(id, glyph) }

    /// A My Emoji hands back its `<:name:id>` token; a standard one its glyph.
    private func pickValue(_ id: String, _ native: String, _ name: String) -> String {
        native.isEmpty ? "<:\(name):\(id)>" : native
    }

    private func cell(_ id: String, _ glyph: String, _ name: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Group {
                if glyph.isEmpty && id.hasPrefix("p_") { PersonalEmojiImage(id: id, name: name, size: 32) }
                else if glyph.isEmpty { ServerEmojiImage(serverId: serverId, id: id, name: name, size: 32) }
                else { Text(glyph).font(.system(size: 28)) }
            }
            .frame(maxWidth: .infinity, minHeight: 40)
        }
        .buttonStyle(.plain).accessibilityLabel(glyph.isEmpty ? ":\(name):" : name)
    }
}

/// The `:query` autocomplete above the composer (desktop composer emoji suggestions).
struct EmojiSuggestions: View {
    let draft: String
    var serverId: String? = nil
    var serverName: String? = nil
    let onPick: (Int, String, String) -> Void
    var body: some View {
        let engine = Core.shared.engine
        if let q = engine.emojiOpenQuery(draft: draft), !SuggestionGate.closed(draft, at: Int(q.start)) {
            let hits = engine.emojiSearchFor(serverId: serverId, query: q.query, limit: 8)
            if !hits.isEmpty {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ClText("EMOJI MATCHING :\(q.query)", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 14).padding(.vertical, 4)
                        ForEach(hits, id: \.id) { h in
                            let custom = h.native.isEmpty
                            let personal = custom && h.id.hasPrefix("p_")
                            Button {
                                engine.recordEmojiUse(id: h.id)
                                let glyph = custom ? ":\(h.name): " : h.native
                                let s = Int(q.start)
                                let head = Array(draft.utf16.prefix(s))
                                let after = String(utf16CodeUnits: head, count: head.count) + glyph
                                SuggestionGate.picked(after, at: s, end: (after as NSString).length)
                                onPick(s, h.id, glyph)
                            } label: {
                                HStack(spacing: 12) {
                                    if personal { PersonalEmojiImage(id: h.id, name: h.name, size: 24) } else if custom { ServerEmojiImage(serverId: serverId, id: h.id, name: h.name, size: 24) } else { Text(h.native).font(.system(size: 22)) }
                                    ClText(":\(h.shortcode):", Cl.Roles.body, tone: .secondary, lines: 1)
                                    Spacer()
                                    // Desktop's hint column: "My Emojis" or the owning server's name.
                                    if custom { ClText(personal ? "My Emojis" : (serverName ?? "Custom"), Cl.Roles.caption, tone: .tertiary, lines: 1) }
                                }
                                .padding(.horizontal, 14).padding(.vertical, 8).contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.vertical, 6)
                }
                // As tall as its rows (a ScrollView alone filled the whole cap), on the popup surface (deep + hairline).
                .frame(height: min(168, CGFloat(hits.count) * 40 + 12))
                .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
                .overlay(RoundedRectangle(cornerRadius: 14).stroke(Cl.Colors.border, lineWidth: 1))
                .padding(.horizontal, 12).padding(.vertical, 4)
            }
        }
    }
}
