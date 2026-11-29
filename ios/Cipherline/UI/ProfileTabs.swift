import SwiftUI

// Profile editor tabs on iOS: Style (theme, decoration, effect, preview as Everyone / A friend),
// Showcase (level, blocks, featured achievements, links, games, Steam, interests) and Privacy
// (preset + per-field "friends only"). Twin of Android ProfileStyleShowcase.kt / ProfileEditor.kt.
// Every change saves as it is made through PATCH /auth/profile; the server enforces the rules.
// iOS: written blind — it has not been built or run.

let interestGroups: [(String, [(String, String)])] = [
    ("Games", [("fps", "Shooters"), ("rpg", "RPGs"), ("mmo", "MMOs"), ("strategy", "Strategy"), ("moba", "MOBAs"), ("survival", "Survival"), ("sandbox", "Sandbox"), ("roguelike", "Roguelikes"), ("racing", "Racing"), ("fighting-games", "Fighting games"), ("puzzle-games", "Puzzle games"), ("indie-games", "Indie games"), ("horror-games", "Horror games"), ("simulation", "Simulation"), ("sports-games", "Sports games"), ("retro-gaming", "Retro gaming"), ("tabletop-rpg", "Tabletop RPGs")]),
    ("Music", [("indie-music", "Indie"), ("hip-hop", "Hip-hop"), ("electronic", "Electronic"), ("rock", "Rock"), ("metal", "Metal"), ("jazz", "Jazz"), ("classical", "Classical"), ("lofi", "Lo-fi"), ("pop", "Pop"), ("k-pop", "K-pop"), ("synthwave", "Synthwave"), ("live-music", "Live music"), ("guitar", "Guitar"), ("making-music", "Making music")]),
    ("Hobbies", [("anime", "Anime"), ("movies", "Movies"), ("reading", "Reading"), ("writing", "Writing"), ("drawing", "Drawing"), ("photography", "Photography"), ("cooking", "Cooking"), ("baking", "Baking"), ("hiking", "Hiking"), ("travel", "Travel"), ("fitness", "Fitness"), ("running", "Running"), ("cycling", "Cycling"), ("board-games", "Board games"), ("chess", "Chess"), ("coffee", "Coffee"), ("pets", "Pets"), ("cars", "Cars"), ("skateboarding", "Skateboarding")]),
    ("Tech", [("programming", "Programming"), ("open-source", "Open source"), ("linux", "Linux"), ("privacy", "Privacy"), ("pc-building", "PC building"), ("hardware", "Hardware"), ("3d-printing", "3D printing"), ("ai", "AI"), ("cybersecurity", "Cybersecurity"), ("game-dev", "Game dev"), ("robotics", "Robotics"), ("space", "Space")]),
]
let interestsMax = 8
func interestLabel(_ id: String) -> String { interestGroups.flatMap { $0.1 }.first { $0.0 == id }?.1 ?? id }

private let themes: [(String, String, (String, String))] = [
    ("lume", "Lume", ("#25e0c8", "#0e8f7c")), ("glow", "Glow", ("#ffc94d", "#ff6b5e")), ("flash", "Flash", ("#ff6b5e", "#b23a30")),
    ("deep-sea", "Deep sea", ("#5e8ee0", "#25e0c8")), ("tide", "Tide", ("#4ade80", "#25e0c8")), ("abyss", "Abyss", ("#243056", "#0b0f1e")),
    ("coral", "Coral", ("#ff8fb1", "#ff6b5e")), ("sunken", "Sunken", ("#ffc94d", "#0e8f7c")),
]

/// Desktop / Android profile tabs: Basics · Style · Showcase · Privacy, at the top of the pane.
struct ProfileTabBar: View {
    @Binding var selected: Int
    private let tabs = ["Basics", "Style", "Showcase", "Privacy"]
    var body: some View {
        // B6 (Android): share the width while the labels fit; scroll sideways only when they truly don't (large text).
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 2) { ForEach(Array(tabs.enumerated()), id: \.offset) { i, t in tab(i, t, fill: true).fixedSize(horizontal: true, vertical: false).frame(maxWidth: .infinity) } }
                .padding(4).background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 2) { ForEach(Array(tabs.enumerated()), id: \.offset) { i, t in tab(i, t, fill: false) } }.padding(4)
            }
            .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 14))
        }
    }
    private func tab(_ i: Int, _ t: String, fill: Bool) -> some View {
        Button { selected = i } label: {
            ClText(t, Cl.Roles.label, tone: i == selected ? .accent : .tertiary, lines: 1)
                .padding(.horizontal, 12)
                .frame(maxWidth: fill ? .infinity : nil, minHeight: 44)
                .background(i == selected ? Cl.Colors.lume.opacity(0.14) : .clear, in: RoundedRectangle(cornerRadius: 11))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(t) tab")
        .accessibilityAddTraits(i == selected ? [.isSelected, .isButton] : .isButton)
    }
}

/// Style (1) · Showcase (2) · Privacy (3); Basics lives in the Profile pane itself.
struct ProfileTabsView: View {
    let tab: Int
    @State private var me: [String: Any]?
    @State private var failed = false
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let m = me {
                switch tab { case 1: StyleTab(me: m, reload: reload); case 2: ShowcaseTab(me: m, reload: reload); default: PrivacyTab(me: m, reload: reload) }
            } else {
                ClText(failed ? "Couldn’t load your profile." : "Loading…", Cl.Roles.caption, tone: .tertiary)
                if failed { ClButton("Try again", variant: .ghost, size: .sm) { Task { await reload() } } }
            }
        }
        .task { await reload() }
    }
    /// Patient read (cl_sync::own_me): transient failures retry with back-off before "Couldn’t load your profile." + Try again shows.
    func reload() async {
        failed = false
        do {
            let s = try await Core.shared.engine.authMeJson()
            guard let o = (try? JSONSerialization.jsonObject(with: Data(s.utf8))) as? [String: Any] else { failed = true; return }
            me = o
        } catch { failed = true }
    }
}

private struct Segmented: View {
    let options: [String]; let selected: Int; let onPick: (Int) -> Void
    var body: some View {
        HStack(spacing: 2) {
            ForEach(Array(options.enumerated()), id: \.offset) { i, o in
                Button { onPick(i) } label: { ClText(o, Cl.Roles.label, tone: i == selected ? .accent : .secondary, lines: 1).frame(maxWidth: .infinity, minHeight: 40).background(i == selected ? Cl.Colors.lume.opacity(0.16) : .clear, in: RoundedRectangle(cornerRadius: 10)) }.buttonStyle(.plain).accessibilityLabel(o)
            }
        }.padding(3).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 12))
    }
}

/// What the Style pickers need from the SERVER to decide which tiles are open (the core's `cosmeticItemStates` does the
/// deciding). A lookup that fails stays nil = "not unlocked", never a guess; the level and claimed seasons come from `me`.
private struct CosmeticFacts { var loaded = false; var achievements: [String]?; var eggCount: UInt32?; var foundEggs: [String]? }

private func loadCosmeticFacts() async -> CosmeticFacts {
    var f = CosmeticFacts()
    let id = Core.shared.me ?? ""
    if let a = try? await apiObj("GET", "/users/\(id)/achievements"), let arr = a["unlocked"] as? [Any] {
        f.achievements = arr.compactMap { e in (e as? String) ?? ((e as? [String: Any])?["id"] as? String) ?? ((e as? [String: Any])?["achievement_id"] as? String) }
    }
    // The server's egg count is the public egg-hunter badge; no badge at all = below the first tier = 0 (only when the lookup worked).
    if let pub = try? await apiObj("GET", "/auth/users/\(id)"), let bs = pub["badges"] as? [[String: Any]] {
        f.eggCount = UInt32((bs.first { ($0["badge_id"] as? String) == "egg-hunter" }?["count"] as? Int).map { max(0, min($0, 1000)) } ?? 0)
    }
    // Which SINGLE egg was found is known only on this device (the server never lists eggs back), like desktop's local found set.
    if let d = Core.shared.engine.achSnapshot().data(using: .utf8), let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any],
       let found = (o["eggs"] as? [String: Any])?["found"] as? [String] { f.foundEggs = found }
    f.loaded = true
    return f
}

/// DISPLAY data for the Level / Achievements card (NOT used to unlock anything: the Style pickers use `CosmeticFacts` + the core).
private struct LevelHolder { var level = 0; var eggCount = 0; var achievements = Set<String>(); var claimed = Set<String>() }

private func holder(for me: [String: Any]) async -> LevelHolder {
    var h = LevelHolder()
    let id = Core.shared.me ?? ""
    h.level = ((me["profile_level"] as? [String: Any])?["level"] as? Int) ?? 0
    h.claimed = Set((me["cosmetic_claims"] as? [String]) ?? [])
    if let a = try? await apiObj("GET", "/users/\(id)/achievements"), let arr = a["unlocked"] as? [Any] {
        h.achievements = Set(arr.compactMap { e in (e as? String) ?? ((e as? [String: Any])?["id"] as? String) ?? ((e as? [String: Any])?["achievement_id"] as? String) })
    }
    if let pub = try? await apiObj("GET", "/auth/users/\(id)"), let bs = pub["badges"] as? [[String: Any]] { h.eggCount = (bs.first { ($0["badge_id"] as? String) == "egg-hunter" }?["count"] as? Int) ?? 0 }
    return h
}

private func cosmeticHolder(_ me: [String: Any], _ f: CosmeticFacts) -> CosmeticHolderFfi {
    let lvl = ((me["profile_level"] as? [String: Any])?["level"] as? Int).flatMap { $0 >= 0 ? UInt32($0) : nil }
    return CosmeticHolderFfi(loaded: f.loaded, level: lvl, eggCount: f.eggCount, foundEggs: f.foundEggs, achievements: f.achievements, claimed: me["cosmetic_claims"] as? [String])
}

private struct OptionControls: View {
    let specs: [OptSpec]; @Binding var value: [String: Any]; let onChange: () -> Void
    var body: some View {
        ForEach(Array(specs.enumerated()), id: \.offset) { _, sp in
            switch sp {
            case .hue(let label):
                ClSectionLabel(text: label, tone: .tertiary, padded: false)
                HueOption(cur: value["h"] as? Int) { h in if let h { value["h"] = h } else { value.removeValue(forKey: "h") }; onChange() }
            case .range(let key, let label, let words):
                ClSectionLabel(text: label, tone: .tertiary, padded: false)
                Segmented(options: words, selected: (value[key] as? Int ?? 2) - 1) { value[key] = $0 + 1; onChange() }
            case .choice(let label, let choices, let def):
                ClSectionLabel(text: label, tone: .tertiary, padded: false)
                Segmented(options: choices, selected: value["p"] as? Int ?? def) { value["p"] = $0; onChange() }
            case .colour(let label, let choices):
                ClSectionLabel(text: label, tone: .tertiary, padded: false)
                FlowLayoutV2(spacing: 8) { ForEach(Array(choices.enumerated()), id: \.offset) { i, c in
                    Button { value["c"] = i; onChange() } label: { Circle().fill(Color(hexLoose: c.1)).frame(width: 40, height: 40).overlay(Circle().stroke((value["c"] as? Int ?? 0) == i ? Cl.Colors.text : Cl.Colors.border, lineWidth: 2)) }.buttonStyle(.plain).accessibilityLabel(c.0)
                } }
            case .image(let label):
                ClSectionLabel(text: label, tone: .tertiary, padded: false)
                // keepsake-rain's picture (desktop ImageSourceControl): your avatar, or one of YOUR My Emojis (PNG / WebP / GIF).
                let usable = Core.shared.engine.myEmojis().filter { ["image/webp", "image/png", "image/gif"].contains($0.mime) }.prefix(24)
                let cur = value["m"] as? String ?? "avatar"
                FlowLayoutV2(spacing: 8) {
                    Button { value.removeValue(forKey: "m"); onChange() } label: {
                        ClAvatar(id: Core.shared.me ?? "", name: "me", size: 34).frame(width: 48, height: 48)
                            .background(RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.surface))
                            .overlay(RoundedRectangle(cornerRadius: 12).stroke(cur == "avatar" ? Cl.Colors.lume : Cl.Colors.border, lineWidth: cur == "avatar" ? 2 : 1))
                    }.buttonStyle(.plain).accessibilityLabel("\(label): Your avatar")
                    ForEach(Array(usable), id: \.id) { e in
                        Button { value["m"] = e.id; onChange() } label: {
                            PersonalEmojiImage(id: e.id, name: e.name, size: 32).frame(width: 48, height: 48)
                                .background(RoundedRectangle(cornerRadius: 12).fill(Cl.Colors.surface))
                                .overlay(RoundedRectangle(cornerRadius: 12).stroke(cur == e.id ? Cl.Colors.lume : Cl.Colors.border, lineWidth: cur == e.id ? 2 : 1))
                        }.buttonStyle(.plain).accessibilityLabel("\(label): \(e.name)")
                    }
                }
                ClText(usable.isEmpty ? "Add a PNG, WebP or GIF to My Emojis to rain it instead of your avatar." : "Friends see your emoji once their app has it; everyone else sees soft droplets.", Cl.Roles.caption, tone: .tertiary)
            }
        }
    }
    private func swatch(_ h: Int?, _ c: Color, _ label: String) -> some View {
        Button { if let h { value["h"] = h } else { value.removeValue(forKey: "h") }; onChange() } label: {
            Circle().fill(h == nil ? Cl.Colors.surface : c).frame(width: 40, height: 40).overlay(Circle().stroke((value["h"] as? Int) == h ? Cl.Colors.text : Cl.Colors.border, lineWidth: 2))
                .overlay(h == nil ? Image(systemName: "xmark").font(.system(size: 12)).foregroundStyle(Cl.Colors.faint) : nil)
        }.buttonStyle(.plain).accessibilityLabel(label)
    }
}

/// B5 (profile-polish, Android `HueOption`): Match theme, hue presets, and a "Custom" dot that swaps the
/// dots for a hue slider IN PLACE with a live swatch; stored exactly as desktop (`h` 0–359), saved after a pause.
private func hueSwatch(_ h: Int) -> Color { Color(hue: Double(h) / 360, saturation: 0.55, brightness: 0.95) }
private struct HueOption: View {
    let cur: Int?
    let onChange: (Int?) -> Void
    @State private var custom: Bool?
    @State private var h: Double = 0
    @State private var gen = 0
    var body: some View {
        let isCustom = custom ?? (cur.map { !huePresets.contains($0) } ?? false)
        if !isCustom {
            FlowLayoutV2(spacing: 8) {
                Button { onChange(nil) } label: {
                    Circle().fill(Cl.Colors.surface).frame(width: 40, height: 40)
                        .overlay(Circle().strokeBorder(cur == nil ? Cl.Colors.lume : Cl.Colors.border, lineWidth: cur == nil ? 2 : 1))
                        .overlay(ClIconView(icon: .close, size: 14, color: Cl.Colors.faint))
                }.buttonStyle(.plain).accessibilityLabel("Match theme").accessibilityAddTraits(cur == nil ? .isSelected : [])
                ForEach(huePresets, id: \.self) { p in
                    Button { onChange(p) } label: {
                        Circle().fill(hueSwatch(p)).frame(width: 40, height: 40).overlay(Circle().strokeBorder(cur == p ? Cl.Colors.text : Cl.Colors.border, lineWidth: cur == p ? 2 : 1))
                    }.buttonStyle(.plain).accessibilityLabel("Colour, \(p) degrees").accessibilityAddTraits(cur == p ? .isSelected : [])
                }
                Button { custom = true; h = Double(cur ?? huePresets.first ?? 0); if cur == nil { onChange(huePresets.first) } } label: {
                    Circle().fill(AngularGradient(colors: stride(from: 0, through: 360, by: 60).map { hueSwatch(min($0, 359)) }, center: .center)).frame(width: 40, height: 40)
                        .overlay(Circle().strokeBorder(Cl.Colors.border, lineWidth: 1))
                        .overlay(ClIconView(icon: .edit, size: 14, color: .white))
                }.buttonStyle(.plain).accessibilityLabel("Custom colour")
            }
        } else {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 10) {
                    Circle().fill(hueSwatch(Int(h))).frame(width: 32, height: 32).overlay(Circle().strokeBorder(Color.white.opacity(0.4), lineWidth: 1))
                    ClText("\(Int(h))°", Cl.Roles.monoSm, tone: .secondary)
                    Spacer()
                    ClButton("Presets", variant: .ghost, size: .sm, icon: .back) { custom = false }
                }
                LinearGradient(colors: (0...6).map { hueSwatch($0 * 59) }, startPoint: .leading, endPoint: .trailing).frame(height: 10).clipShape(RoundedRectangle(cornerRadius: 5))
                ClSlider(value: h, onChange: { v in
                    h = v; gen += 1; let g = gen
                    // One PATCH per settle, not one per drag frame (Android waits 450 ms too).
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.45) { if g == gen, Int(h) != cur { onChange(Int(h)) } }
                }, min: 0, max: 359, step: 1, label: "Colour hue")
            }
            .onAppear { h = Double(cur ?? huePresets.first ?? 0) }
        }
    }
}

private struct ItemTile<Art: View>: View {
    let label: String; let on: Bool; let unlocked: Bool; let lock: String; let tap: () -> Void; @ViewBuilder let art: () -> Art
    var body: some View {
        Button(action: tap) {
            VStack(spacing: 2) {
                ZStack { art(); if !unlocked { Color.black.opacity(0.45); VStack { Spacer(); ClText(lock, Cl.Roles.caption, tone: .secondary, lines: 1) } } }
                    .frame(maxWidth: .infinity).frame(height: 64).background(Cl.Colors.surface).clipShape(RoundedCornerShape14()).overlay(RoundedCornerShape14().stroke(on ? Cl.Colors.lume : Cl.Colors.border, lineWidth: on ? 2 : 1))
                ClText(label, Cl.Roles.caption, tone: on ? .accent : .tertiary, lines: 1)
            }
        }.buttonStyle(.plain).accessibilityLabel(label + (unlocked ? "" : ", locked"))
    }
}
private struct RoundedCornerShape14: Shape { func path(in r: CGRect) -> Path { RoundedRectangle(cornerRadius: 14).path(in: r) } }

private struct StyleTab: View {
    @State private var customOpen = false
    let me: [String: Any]; let reload: () async -> Void
    @State private var facts = CosmeticFacts()
    @State private var deco: String?; @State private var decoOpts: [String: Any] = [:]
    @State private var fx: String?; @State private var fxOpts: [String: Any] = [:]
    @State private var asFriend = false; @State private var hint: String?; @State private var note: String?
    private var look: CosmeticLook { CosmeticLook(me) }
    var body: some View {
        let myId = Core.shared.me ?? ""
        // The core decides what is open (never optimistic: until the lookups finish every non-free tile is locked / "Checking…").
        let holder = cosmeticHolder(me, facts)
        let today = cosmeticToday()
        let decoState = Dictionary(cosmeticItemStates(kind: "decoration", holder: holder, today: today).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let fxState = Dictionary(cosmeticItemStates(kind: "effect", holder: holder, today: today).map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        Group {
            SdCard(title: "Preview") {
                Segmented(options: ["Everyone", "A friend"], selected: asFriend ? 1 : 0) { asFriend = $0 == 1 }
                // ios-round-2 (profile-preview): a miniature of the REAL profile page from the same pieces.
                StylePreviewBody(me: me, themeHex: previewHex, look: CosmeticLook(decoration: deco, decoOpts: decoOpts, effect: fx, effectOpts: fxOpts, tintHex: look.tintHex), asFriend: asFriend)
                    .padding(.top, 10)
            }
            SdCard(title: "Profile theme") {
                if !customOpen {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 64), spacing: 10)], spacing: 10) {
                    Button { setTheme(nil) } label: { VStack { RoundedRectangle(cornerRadius: 14).fill(Cl.Colors.surface).frame(height: 52).overlay(Image(systemName: "xmark").foregroundStyle(Cl.Colors.faint)); ClText("None", Cl.Roles.caption, tone: .tertiary) } }.buttonStyle(.plain)
                    ForEach(themes, id: \.0) { t in ClTracked { Button { setTheme(t.2) } label: { VStack { ProfileGradient(top: Color(hexLoose: t.2.0), bottom: Color(hexLoose: t.2.1)).frame(height: 52).clipShape(RoundedRectangle(cornerRadius: 14)); ClText(t.1, Cl.Roles.caption, tone: .tertiary) } }.buttonStyle(.plain).accessibilityLabel("\(t.1) theme") }}
                    // B2: "Custom" swaps the palette for the picker in place (the preview rides above it).
                    Button { customOpen = true } label: { VStack { RoundedRectangle(cornerRadius: 14).fill(AngularGradient(colors: [.red, .yellow, .green, .cyan, .blue, .purple, .red], center: .center)).frame(height: 52).overlay(Image(systemName: "pencil").foregroundStyle(.white)); ClText("Custom", Cl.Roles.caption, tone: .tertiary) } }.buttonStyle(.plain).accessibilityLabel("Custom theme")
                }
                } else {
                    ClButton("Back to presets", variant: .ghost, size: .sm, icon: .chevronLeft) { customOpen = false; tryTheme = nil }
                }
                ThemeStudio(me: me, cur: curTheme, busy: false, onPreview: { tryTheme = $0 }, setTheme: { setTheme($0) }, customOpen: customOpen)
            }
            SdCard(title: "Avatar decoration") {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 84), spacing: 10)], spacing: 10) {   // B4: fills the width
                    ItemTile(label: "None", on: deco == nil, unlocked: true, lock: "", tap: { deco = nil; decoOpts = [:]; patch(["avatar_decoration": NSNull(), "cosmetic_options": ["d": NSNull()]]) }) { Image(systemName: "xmark").foregroundStyle(Cl.Colors.faint) }
                    ForEach(decorations) { it in ClTracked {
                        let acc = cosmeticAccess(decoState[it.id], equipped: deco == it.id)
                        ItemTile(label: it.label, on: deco == it.id, unlocked: acc.selectable, lock: acc.lock, tap: {
                            if !acc.selectable { hint = it.label + ": " + acc.reason; return }
                            let (prevDeco, prevOpts) = (deco, decoOpts)
                            hint = nil; deco = it.id; decoOpts = [:]
                            patch(["avatar_decoration": it.id, "cosmetic_options": ["d": NSNull()]], revert: { deco = prevDeco; decoOpts = prevOpts })
                        }) { DecoratedAvatar(id: myId, name: me["username"] as? String ?? "", size: 34, look: CosmeticLook(decoration: it.id, decoOpts: deco == it.id ? decoOpts : [:], tintHex: look.tintHex), motion: .card, animate: false) }
                    }}
                }
                if let hint { ClText(hint, Cl.Roles.bodySm, tone: .warm).padding(.top, 8) }
                if let note, !note.hasPrefix("Saved") { ClText(note, Cl.Roles.bodySm, tone: .careful).padding(.top, 8) }
                if let d = deco {
                    if let it = decorations.first(where: { $0.id == d }) { ClText(it.blurb, Cl.Roles.caption, tone: .tertiary).padding(.top, 8) }
                    OptionControls(specs: optionSpecs(decoration: true, id: d), value: $decoOpts) { patch(["cosmetic_options": ["d": decoOpts]]) }
                }
            }
            SdCard(title: "Profile effect") {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 84), spacing: 10)], spacing: 10) {   // B4: fills the width
                    ItemTile(label: "None", on: fx == nil, unlocked: true, lock: "", tap: { fx = nil; fxOpts = [:]; patch(["profile_effect": NSNull(), "cosmetic_options": ["e": NSNull()]]) }) { Image(systemName: "xmark").foregroundStyle(Cl.Colors.faint) }
                    ForEach(effects) { it in ClTracked {
                        let acc = cosmeticAccess(fxState[it.id], equipped: fx == it.id)
                        ItemTile(label: it.label, on: fx == it.id, unlocked: acc.selectable, lock: acc.lock, tap: {
                            if !acc.selectable { hint = it.label + ": " + acc.reason; return }
                            let (prevFx, prevOpts) = (fx, fxOpts)
                            hint = nil; fx = it.id; fxOpts = [:]
                            patch(["profile_effect": it.id, "cosmetic_options": ["e": NSNull()]], revert: { fx = prevFx; fxOpts = prevOpts })
                        }) { ProfileEffectLayer(effect: it.id, opts: fx == it.id ? fxOpts : [:], tintHex: look.tintHex, motion: .card) }
                    }}
                }
                if let f = fx {
                    if let it = effects.first(where: { $0.id == f }) { ClText(it.blurb, Cl.Roles.caption, tone: .tertiary).padding(.top, 8) }
                    OptionControls(specs: optionSpecs(decoration: false, id: f), value: $fxOpts) { patch(["cosmetic_options": ["e": fxOpts]]) }
                }
                if let note { ClText(note, Cl.Roles.bodySm, tone: note.hasPrefix("Saved") ? .ok : .careful).padding(.top, 8) }
            }
        }
        .task { facts = await loadCosmeticFacts(); let l = CosmeticLook(me); deco = l.decoration; decoOpts = l.decoOpts; fx = l.effect; fxOpts = l.effectOpts }
    }
    @State private var tryTheme: (String, String)?
    private var curTheme: (String, String)? { (me["profile_theme"] as? [String: Any]).flatMap { t in (t["primary"] as? String).flatMap { a in (t["accent"] as? String).map { (a.lowercased(), $0.lowercased()) } } } }
    private var previewHex: (String, String)? { if let t = tryTheme { return t }; if let t = me["profile_theme"] as? [String: Any], let a = t["primary"] as? String, let b = t["accent"] as? String { return (a, b) }; return nil }
    private var previewColors: [Color] { if let t = tryTheme { return [Color(hexLoose: t.0), Color(hexLoose: t.1)] }; if let t = me["profile_theme"] as? [String: Any], let a = t["primary"] as? String, let b = t["accent"] as? String { return [Color(hexLoose: a), Color(hexLoose: b)] }; return [Cl.Colors.raise, Cl.Colors.deep] }
    /// A rejected save (a locked item, 403) reverts the preview to what is saved and shows the server's reason.
    private func patch(_ body: [String: Any], revert: @escaping () -> Void = {}) { Task { do { _ = try await apiObj("PATCH", "/auth/profile", body); note = "Saved."; await reload() } catch { revert(); note = errorText(error) } } }
    private func setTheme(_ t: (String, String)?) { patch(["profile_theme": t.map { ["primary": $0.0, "accent": $0.1] } ?? NSNull()]) }
}

private struct ShowcaseTab: View {
    let me: [String: Any]; let reload: () async -> Void
    @State private var holderState = LevelHolder()
    @State private var blocks: [String] = []; @State private var top: [String] = []
    @State private var picked: [String] = []; @State private var note: String?
    @State private var links: [(String, String)] = []; @State private var platform = "github"; @State private var linkInput = ""
    @State private var games: [String] = []; @State private var gameInput = ""
    @State private var allLocked = false
    @ClReduceMotion private var reduceMotion
    var body: some View {
        let lvl = me["profile_level"] as? [String: Any]
        let level = lvl?["level"] as? Int ?? 0
        let slots = lvl?["showcase_slots"] as? Int ?? showcaseSlots(level)
        Group {
            SdCard(title: "Your level") {
                LevelBar(level: level, points: lvl?["points"] as? Int ?? 0)
                ClText("Achievements and easter eggs earn points. Levels add showcase slots and unlock decorations and effects. Achievements are counted on the desktop app; yours appear here once unlocked.", Cl.Roles.caption, tone: .tertiary).padding(.top, 8)
                if holderState.eggCount > 0 { ClText("\(holderState.eggCount) easter egg\(holderState.eggCount == 1 ? "" : "s") found", Cl.Roles.caption, tone: .accent) }
            }
            SdCard(title: "Showcase") {
                FlowLayoutV2(spacing: 6) { ForEach(showcaseBlocks, id: \.self) { b in
                    let on = blocks.contains(b), full = blocks.count >= slots && !on
                    Button { blocks = on ? blocks.filter { $0 != b } : blocks + [b] } label: { ClText(blockLabels[b] ?? b, Cl.Roles.label, tone: on ? .accent : (full ? .tertiary : .secondary), lines: 1).padding(.horizontal, 14).frame(minHeight: 40).background(on ? Cl.Colors.lume.opacity(0.16) : Cl.Colors.surface, in: Capsule()) }.buttonStyle(.plain).disabled(full)
                } }
                ForEach(Array(blocks.enumerated()), id: \.offset) { i, b in
                    HStack { ClText("\(i + 1). \(blockLabels[b] ?? b)", Cl.Roles.body); Spacer()
                        ClButton("Up", variant: .link, size: .sm, enabled: i > 0) { blocks.swapAt(i, i - 1) }
                        ClButton("Down", variant: .link, size: .sm, enabled: i < blocks.count - 1) { blocks.swapAt(i, i + 1) } }
                }
            }
            SdCard(title: "Top achievements", info: "Up to 3 unlocked achievements. Needs the “Top achievements” block above.") {
                let unlockedList = achievements.filter { holderState.achievements.contains($0.id) }
                if unlockedList.isEmpty { ClText("No achievements unlocked yet. They are earned on the desktop app (messages, calls, verifying safety numbers…).", Cl.Roles.caption, tone: .tertiary) }
                ForEach(unlockedList) { a in
                    let on = top.contains(a.id), full = top.count >= 3 && !on
                    Button { top = on ? top.filter { $0 != a.id } : top + [a.id] } label: { HStack { Image(systemName: "medal.fill").foregroundStyle(Cl.Colors.glow); VStack(alignment: .leading, spacing: 0) { ClText(a.name, Cl.Roles.rowTitle, lines: 1); ClText(a.description, Cl.Roles.caption, tone: .tertiary) }; Spacer(); if on { ClText("Featured", Cl.Roles.caption, tone: .accent) } }.frame(minHeight: 52) }.buttonStyle(.plain).disabled(full)
                }
                ClButton("Save showcase") { save(["profile_showcase": ["blocks": top.isEmpty || blocks.contains("achievements") ? blocks : blocks + ["achievements"], "top_achievements": top]]) }.padding(.top, 10)
                let locked = achievements.filter { !holderState.achievements.contains($0.id) }
                // ios-profile item 7 (owner 2026-11-20: "a huge long list of achievements I haven't unlocked yet"): like Android
                // (ProfileStyleShowcase.kt), the first 4 locked ones, then "Show all N" / "Show fewer".
                if !locked.isEmpty { ClSectionLabel(text: "Still to earn · \(locked.count)", tone: .tertiary, padded: false).padding(.top, 12); ForEach(allLocked ? locked : Array(locked.prefix(4))) { a in HStack { Image(systemName: "lock.fill").foregroundStyle(Cl.Colors.faint); VStack(alignment: .leading, spacing: 0) { ClText(a.secret ? "???" : a.name, Cl.Roles.rowTitle, tone: .tertiary, lines: 1); ClText(a.secret ? "A secret achievement." : a.description, Cl.Roles.caption, tone: .tertiary) } }.frame(minHeight: 48).transition(.opacity) }
                    if locked.count > 4 {
                        ClButton(allLocked ? "Show fewer" : "Show all \(locked.count)", variant: .link, size: .sm) {
                            if reduceMotion { allLocked.toggle() } else { withAnimation(.easeInOut(duration: 0.25)) { allLocked.toggle() } }
                        }
                        .accessibilityHint(allLocked ? "Shows the first four only" : "Lists every achievement still to earn")
                    }
                }
            }
            SdCard(title: "Links", info: "Up to \(linksMax). Handles only: we build the link, so it can only point at the platform. Others see “Unverified”.") {
                ForEach(Array(links.enumerated()), id: \.offset) { i, l in HStack { Image(systemName: "globe").foregroundStyle(Cl.Colors.lume); ClText("\(linkRules[l.0]?.label ?? l.0) · \(displayHandle(l.0, l.1))", Cl.Roles.body, lines: 1); Spacer(); ReorderArrows(index: i, count: links.count, what: linkRules[l.0]?.label ?? l.0) { links.move(fromOffsets: IndexSet(integer: i), toOffset: $0 > i ? $0 + 1 : $0) }; ClButton("Remove", variant: .link, size: .sm) { links.remove(at: i) } }.frame(minHeight: 48) }
                if links.count < linksMax, let rule = linkRules[platform] {
                    ClSelect(value: platform, onChange: { platform = $0; linkInput = "" }, options: linkPlatforms.map { SdOption(value: $0, label: linkRules[$0]?.label ?? $0) }, label: "Platform", fill: true).padding(.top, 8)
                    let parsed = linkInput.isEmpty ? nil : parseLinkInput(platform, linkInput)
                    ClInput(text: $linkInput, placeholder: rule.placeholder, helper: (!linkInput.isEmpty && parsed == nil) ? (linkInput.contains("://") ? "Paste a \(rule.label) profile link or just the handle. Other websites are not allowed." : "\(rule.label): use \(rule.hint).") : rule.hint).padding(.top, 8)
                    ClButton("Add link", variant: .ghost, size: .sm, enabled: parsed != nil) { if let h = parsed, !links.contains(where: { $0.0 == platform && $0.1 == h }) { links.append((platform, h)) }; linkInput = "" }.padding(.top, 8)
                }
                ClButton("Save links") { save(["links": links.map { ["platform": $0.0, "handle": $0.1] }]) }.padding(.top, 10)
            }
            SdCard(title: "Favorite games") {
                ForEach(Array(games.enumerated()), id: \.element) { gi, g in HStack { Image(systemName: "gamecontroller.fill").foregroundStyle(Cl.Colors.lume); ClText(g, Cl.Roles.body, lines: 1); Spacer(); ReorderArrows(index: gi, count: games.count, what: g) { games.move(fromOffsets: IndexSet(integer: gi), toOffset: $0 > gi ? $0 + 1 : $0) }; ClButton("Remove", variant: .link, size: .sm) { games.removeAll { $0 == g } } }.frame(minHeight: 48) }
                if games.count < 5 {
                    ClInput(text: $gameInput, placeholder: "A game you love", helper: "\(gameInput.trimmingCharacters(in: .whitespaces).count)/40")
                    let clean = gameInput.trimmingCharacters(in: .whitespaces)
                    ClButton("Add game", variant: .ghost, size: .sm, enabled: !clean.isEmpty && clean.count <= 40) { if !games.contains(clean) { games.append(clean) }; gameInput = "" }.padding(.top, 8)
                }
                ClButton("Save games") { save(["widgets": ["games": games]]) }.padding(.top, 10)
            }
            SteamCard(me: me, reload: reload)
            DiscordCard()
            SdCard(title: "Interests") {
                ClText("\(picked.count)/\(interestsMax) chosen", Cl.Roles.monoSm, tone: .tertiary)
                ForEach(interestGroups, id: \.0) { g in
                    ClSectionLabel(text: g.0, tone: .tertiary, padded: false)
                    FlowLayoutV2(spacing: 6) { ForEach(g.1, id: \.0) { it in
                        let on = picked.contains(it.0), full = picked.count >= interestsMax && !on
                        Button { picked = on ? picked.filter { $0 != it.0 } : picked + [it.0] } label: { ClText(it.1, Cl.Roles.label, tone: on ? .accent : (full ? .tertiary : .secondary), lines: 1).padding(.horizontal, 14).frame(minHeight: 40).background(on ? Cl.Colors.lume.opacity(0.16) : Cl.Colors.surface, in: Capsule()) }.buttonStyle(.plain).disabled(full)
                    } }
                }
                ClButton("Save interests") { save(["interests": picked]) }.padding(.top, 12)
            }
            if let note { ClText(note, Cl.Roles.bodySm, tone: note.hasPrefix("Saved") ? .ok : .careful) }
        }
        .task {
            holderState = await holder(for: me)
            let sc = me["profile_showcase"] as? [String: Any]
            blocks = (sc?["blocks"] as? [String] ?? []).filter { showcaseBlocks.contains($0) }; top = sc?["top_achievements"] as? [String] ?? []
            picked = (me["interests"] as? [String] ?? []).filter { id in interestGroups.contains { $0.1.contains { $0.0 == id } } }
            links = (me["profile_links"] as? [[String: Any]] ?? []).compactMap { l in (l["platform"] as? String).flatMap { p in (l["handle"] as? String).map { (p, $0) } } }
            games = me["widget_games"] as? [String] ?? []
        }
    }
    private func save(_ body: [String: Any]) { Task { do { _ = try await apiObj("PATCH", "/auth/profile", body); note = "Saved."; await reload() } catch { note = errorText(error) } } }
}

private struct SteamCard: View {
    let me: [String: Any]; let reload: () async -> Void
    @State private var msg: String?
    // SOC-027 (desktop `useSteamConnect`): after the browser round trip the profile is re-read every 3 s and when the app returns
    // to the front, for at most 10 minutes; the wait ends by itself when the server says linked.
    @State private var waitingSince: Date?
    @State private var busy = false
    @State private var confirmUnlink = false
    @Environment(\.scenePhase) private var scenePhase
    var body: some View {
        let steam = (me["steam"] as? [String: Any])?["steam_id"] as? String
        let waiting = waitingSince != nil && steam == nil
        SdCard(title: "Steam", info: "Verification happens on Steam’s own page; we never see your password.") {
            if let steam {
                ClText("Linked: steamcommunity.com/profiles/\(steam)", Cl.Roles.mono, tone: .accent)
                ClButton("Unlink Steam", variant: .ghost, size: .sm) { confirmUnlink = true }.padding(.top, 8).disabled(busy)
                // SOC-028: "Show Steam stats on my profile" (desktop ProfileSteamSection).
                if let me = Core.shared.me { SteamStatsToggle(myUserId: me) }
            } else if waiting {
                HStack(spacing: 10) {
                    ProgressView()
                    VStack(alignment: .leading, spacing: 2) {
                        ClText("Finish in your browser", Cl.Roles.rowTitle)
                        ClText("Sign in on Steam’s page, then come back. This updates by itself.", Cl.Roles.caption, tone: .tertiary)
                    }
                    Spacer()
                    ClButton("Cancel", variant: .ghost, size: .sm) { waitingSince = nil; msg = nil }
                }
            } else {
                ClButton("Connect Steam", size: .sm) {
                    busy = true; msg = nil
                    Task {
                        do { let r = try await apiObj("POST", "/steam/link"); if let u = r["url"] as? String, u.hasPrefix("https://") { waitingSince = Date(); openURL(u) } else { msg = "Couldn’t start Steam linking." } }
                        catch { msg = errorText(error) }
                        busy = false
                    }
                }.disabled(busy)
            }
            if let msg { ClText(msg, Cl.Roles.bodySm, tone: .secondary).padding(.top, 6) }
        }
        .task(id: waitingSince) {
            guard let since = waitingSince else { return }
            while !Task.isCancelled, Date().timeIntervalSince(since) < 600 {
                try? await Task.sleep(nanoseconds: 3_000_000_000)
                if Task.isCancelled { return }
                await reload()
            }
            if !Task.isCancelled { waitingSince = nil }
        }
        .onChange(of: steam) { now in if now != nil, waitingSince != nil { waitingSince = nil; msg = "Steam linked. Your Steam account now shows as verified." } }
        .onChange(of: scenePhase) { ph in if ph == .active, waitingSince != nil { Task { await reload() } } }
        .alert("Unlink Steam?", isPresented: $confirmUnlink) {
            Button("Cancel", role: .cancel) {}
            Button("Unlink", role: .destructive) {
                busy = true
                Task { do { _ = try await apiObj("DELETE", "/steam/link"); msg = "Steam unlinked."; await reload() } catch { msg = errorText(error) }; busy = false }
            }
        } message: { Text("Your verified Steam badge and Steam showcase come off your profile. You can link again any time.") }
    }
}

private let visFields = [("bio", "About me"), ("banner", "Banner"), ("local_time", "Local time"), ("widgets", "Games and interests"), ("links", "Links")]
private let presets = [("public", "Public", "Everyone sees your whole profile."), ("friends_more", "Friends see more", "Local time, favorite games and links are for friends only."), ("private", "Private", "Bio, banner, local time, favorite games and links are for friends only.")]
private func presetFields(_ p: String) -> [String: String] {
    switch p { case "friends_more": ["bio": "everyone", "banner": "everyone", "local_time": "friends", "widgets": "friends", "links": "friends"]
    case "private": Dictionary(uniqueKeysWithValues: visFields.map { ($0.0, "friends") })
    default: Dictionary(uniqueKeysWithValues: visFields.map { ($0.0, "everyone") }) }
}
private func resolveVisibility(_ v: [String: Any]?) -> [String: String] {
    let preset = (v?["preset"] as? String).flatMap { ["public", "friends_more", "private"].contains($0) ? $0 : nil } ?? "public"
    var out = presetFields(preset)
    if let f = v?["fields"] as? [String: Any] { for (k, _) in visFields.map({ ($0.0, 0) }) { if let x = f[k] as? String { out[k] = (x == "everyone" || x == "friends") ? x : "friends" } } }
    return out
}

private struct PrivacyTab: View {
    let me: [String: Any]; let reload: () async -> Void
    @State private var err: String?
    var body: some View {
        let resolved = resolveVisibility(me["profile_visibility"] as? [String: Any])
        let current = ["public", "friends_more", "private"].first { presetFields($0) == resolved } ?? "custom"
        Group {
            SdCard(title: "Who can see this", info: "Your username, #tag, avatar, badges, theme, decoration, effect and pinned eggs are always public.") {
                SdRow(title: "Profile visibility", info: current == "custom" ? "Custom: you set individual fields below. Pick a preset to reset them." : presets.first { $0.0 == current }?.2, first: true, stacked: true) {
                    ClSelect(value: current, onChange: { v in if v != "custom" { save(["preset": v]) } }, options: presets.map { SdOption(value: $0.0, label: $0.1) } + (current == "custom" ? [SdOption(value: "custom", label: "Custom")] : []), label: "Profile visibility", fill: true)
                }
                if let err { ClText(err, Cl.Roles.bodySm, tone: .careful) }
            }
            SdCard(title: "Friends only, per field") {
                ForEach(Array(visFields.enumerated()), id: \.offset) { i, f in
                    SdRow(title: f.1, value: resolved[f.0] == "friends" ? "Friends" : "Everyone", first: i == 0) {
                        ClToggle(isOn: Binding(get: { resolved[f.0] == "friends" }, set: { on in save(["fields": [f.0: on ? "friends" : "everyone"]]) }))
                    }
                }
            }
        }
    }
    private func save(_ patch: [String: Any]) { Task { do { _ = try await apiObj("PATCH", "/auth/profile", ["profile_visibility": patch]); err = nil; await reload() } catch { err = "Could not update who can see your profile. Please try again." } } }
}


/// Desktop `ReorderChips` (SOC-025/026) as two arrows: the order here is the order on the card. Edits stay local until Save.
struct ReorderArrows: View {
    let index: Int
    let count: Int
    let what: String
    let move: (Int) -> Void
    var body: some View {
        if count > 1 {
            HStack(spacing: 0) {
                ForEach([true, false], id: \.self) { up in
                    let to = up ? index - 1 : index + 1
                    let ok = to >= 0 && to < count
                    Button { move(to) } label: { ClIconView(icon: up ? .chevronUp : .chevronDown, size: 18, color: ok ? Cl.Colors.text : Cl.Colors.faint.opacity(0.4)).frame(width: 40, height: 40) }
                        .buttonStyle(.plain).disabled(!ok).accessibilityLabel("Move \(what) \(up ? "up" : "down")")
                }
            }
        }
    }
}


/// profile-preview (Android `StylePreviewBody`): the Style preview drawn from the real profile page's own pieces — the core theme
/// surface + gradient (first colour on top, 165°), the banner picture fading into the page colour, the avatar in the page-coloured
/// ring with decoration + presence + effect, the same `ProfileIdentity` (name, #tag, badges, status), the bio and the tab row.
struct StylePreviewBody: View {
    let me: [String: Any]
    let themeHex: (String, String)?
    let look: CosmeticLook
    let asFriend: Bool
    @State private var prof: UserProfileFfi?
    @State private var extra: [String: Any]?
    @State private var banner: UIImage?
    var body: some View { islandBody.clIsland() }   // the profile card preview is a dark island (spec §4), like the card it previews
    @ViewBuilder private var islandBody: some View {
        let myId = Core.shared.me ?? ""
        let pl = ProfileLook(primary: themeHex?.0, accent: themeHex?.1)
        let bannerH: CGFloat = 64, avatar: CGFloat = 60
        let bannerId = (me["banner_url"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let bio = (me["bio"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        ZStack(alignment: .top) {
            VStack(alignment: .leading, spacing: 0) {
                ZStack {
                    if let t = themeHex { ProfileGradient(top: Color(hexLoose: t.0), bottom: Color(hexLoose: t.1)) } else { ProfileGradient(top: ClDark.Colors.raise, bottom: ClDark.Colors.deep) }
                    if let banner { ClAnimatedPicture(key: bannerId.map { "pbanner:\($0)" }, still: banner, priority: false, maxPx: 720) }
                    if let pl { LinearGradient(stops: [.init(color: .clear, location: 0.55), .init(color: pl.from.opacity(0.85), location: 1)], startPoint: .top, endPoint: .bottom) }
                }
                .frame(height: bannerH).frame(maxWidth: .infinity).clipped()
                VStack(alignment: .leading, spacing: 6) {
                    DecoratedAvatar(id: myId, name: me["username"] as? String ?? "", size: avatar, look: look, status: prof.map { presenceFor($0.status) })
                        .padding(4).background(pl?.ring ?? ClDark.Colors.abyss, in: Circle())
                    if let p = prof { ProfileIdentity(p: p, extra: extra, onLevel: nil, backing: pl?.ring ?? ClDark.Colors.abyss) }
                    else { ClText(me["username"] as? String ?? "", Cl.Roles.display, lines: 1) }
                    if let bio { ClText(bio, Cl.Roles.bodySm, tone: .secondary, lines: 2) }
                }
                .padding(.horizontal, 16).padding(.top, -(avatar / 2 + 4)).padding(.bottom, 10)
                // The real page's tab row, in miniature (Overview selected).
                HStack(spacing: 16) {
                    ForEach(Array(["Overview", "Achievements", "Integrations"].enumerated()), id: \.offset) { i, t in
                        VStack(spacing: 0) {
                            ClText(t, Cl.Roles.caption, tone: i == 0 ? .accent : .secondary, lines: 1).padding(.vertical, 6)
                            Rectangle().fill(i == 0 ? ClDark.Colors.lume : .clear).frame(width: 28, height: 2)
                        }
                    }
                }.padding(.horizontal, 16)
                Rectangle().fill(pl != nil ? Color.white.opacity(0.12) : ClDark.Colors.border).frame(height: 1)
                ClText("Overview", Cl.Roles.caption, tone: .tertiary).padding(.horizontal, 16).padding(.vertical, 10)
            }
            ProfileEffectLayer(effect: look.effect, opts: look.effectOpts, tintHex: look.tintHex, anchor: FxAnchor(x: 16 + avatar / 2 + 4, y: bannerH + 4, r: avatar / 2, banner: bannerH))
                .frame(height: bannerH + 120).allowsHitTesting(false)
        }
        .environment(\.profileLook, pl)
        .background { if let pl { ProfileGradient(top: pl.from, bottom: pl.to) } else { ClDark.Colors.abyss } }
        .clipShape(shape)
        .overlay(shape.strokeBorder(pl.map { LinearGradient(colors: [$0.primary, $0.accent], startPoint: .top, endPoint: .bottom) } ?? LinearGradient(colors: [ClDark.Colors.border, ClDark.Colors.border], startPoint: .top, endPoint: .bottom), lineWidth: pl != nil ? 2 : 1))
        .task(id: Core.shared.me) {
            guard let id = Core.shared.me else { return }
            prof = try? await Core.shared.engine.profile(userId: id)
            extra = try? await apiObj("GET", "/auth/users/\(id)")
        }
        .task(id: bannerId) {
            if let b = bannerId, let bytes = await Core.shared.engine.profileImage(attachmentId: b) { AnimatedMedia.offer("pbanner:\(b)", bytes); banner = ImageGuard.image(bytes) } else { banner = nil }
        }
    }
    private func presenceFor(_ s: String) -> ClPresence { s == "online" ? .online : s == "away" ? .away : s == "dnd" ? .dnd : .offline }
}
