import LiveKit
import SwiftUI

/// call-layouts — twin of Android `calls/CallLayouts.kt` (docs/design/call-layouts.md). WRITTEN BLIND (no Mac this round).
/// Roster when nobody is on camera and nothing is shared; otherwise a paged adaptive Grid (6 a page) with the audio
/// row, or Focus (one item big + a filmstrip of every other camera / share / person). Reports what each item should
/// receive to `CallRoom.setVideoPlan`.

/// Everything `CallStageView.publish` sends to the call, as one value so a single `onChange` sees a consistent set.
struct StagePublication: Equatable {
    let plan: StageLayout.Plan
    let wants: [String: StageLayout.Quality]
    let pip: String?
    let focusKey: String?
}

/// What the person chose (header switch / tap / pin).
final class StageChoice: ObservableObject {
    @Published var userMode: StageLayout.UserMode = .auto
    @Published var focusKey: String?
    @Published var lastWatched: String?
    @Published var plan: StageLayout.Plan?
    /// What the stage last asked to receive (CallStageView.publish), so closing a full-screen viewer can give it back: the stage's
    /// own `wants` has not changed, so nothing republishes it (a share stayed at the full layer after fullscreen).
    var wants: [String: StageLayout.Quality] = [:]
    /// A full-screen viewer is open: its plan is the live one, the stage's changes wait in `wants`.
    var holdsPlan = false
    let order = StableOrder()
    let pick = SpeakerPick()
}

extension CallRoom.Tile {
    var person: StageLayout.Person { StageLayout.Person(id: id, isLocal: isLocal, camera: camera != nil, shareWatched: screen != nil, shareUnwatched: shareGate && screen == nil) }
    /// A tile showing one ITEM of the person: their camera, or their share.
    func forItem(_ kind: StageLayout.Kind) -> CallRoom.Tile {
        switch kind {
        case .camera:
            return CallRoom.Tile(id: id, name: name, isLocal: isLocal, speaking: speaking, micMuted: micMuted, video: camera, encrypted: encrypted, e2ee: e2ee, quality: quality,
                                 isShare: false, videoHidden: videoHidden, hasCamera: hasCamera, lastSpokeAt: lastSpokeAt, mirror: mirror && camera != nil)
                .with(self, gate: false)
        case .share:
            return CallRoom.Tile(id: id, name: name, isLocal: isLocal, speaking: speaking, micMuted: micMuted, video: screen, encrypted: encrypted, e2ee: e2ee, quality: quality,
                                 isShare: true, videoHidden: videoHidden, hasCamera: hasCamera, lastSpokeAt: lastSpokeAt, mirror: false)
                .with(self, gate: false)
        case .shareGate: return self
        }
    }
    private func with(_ o: CallRoom.Tile, gate: Bool) -> CallRoom.Tile {
        var t = self
        t.deafened = o.deafened; t.serverMutedAudio = o.serverMutedAudio; t.serverMutedVideo = o.serverMutedVideo
        t.serverMutedScreenShare = o.serverMutedScreenShare; t.serverDeafened = o.serverDeafened; t.canRenderAnnotations = o.canRenderAnnotations
        t.shareGate = gate; t.viewers = o.viewers; t.viewerNames = o.viewerNames; t.sharing = o.sharing; t.fill = o.fill
        t.camera = o.camera; t.screen = o.screen
        return t
    }
}

/// You first, then by name — stable while people talk.
func rosterOrder(_ tiles: [CallRoom.Tile]) -> [CallRoom.Tile] {
    tiles.sorted { a, b in
        if a.isLocal != b.isLocal { return a.isLocal }
        let x = a.name.lowercased(), y = b.name.lowercased()
        return x != y ? x < y : a.id < b.id
    }
}

struct CallStageView: View {
    @ObservedObject var call: CallRoom
    @ObservedObject var choice: StageChoice
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let inPip: Bool
    let onItemTap: (CallRoom.Tile, StageLayout.Kind) -> Void
    let onMenu: (CallRoom.Tile) -> Void
    let onFullscreen: (CallRoom.Tile, StageLayout.Kind) -> Void
    let onPeople: () -> Void
    let onChrome: () -> Void
    @State private var page = 0
    @State private var stripVisible: Set<String>?

    private func now() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    var body: some View {
        let tiles = call.tiles
        let byId = Dictionary(tiles.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        let people = tiles.map(\.person)
        let speaking = Set(tiles.filter { $0.speaking && !$0.isLocal }.map(\.id))
        let natural = StageLayout.plan(people)
        let selfKey = tiles.first(where: \.isLocal).map { StageLayout.key($0.id, .camera) }
        let stable = choice.order.update(natural.items, speaking: speaking, spoke: Dictionary(tiles.map { ($0.id, $0.lastSpokeAt) }, uniquingKeysWith: { a, _ in a }), now: now(), selfKey: selfKey)
        let cams = Set(natural.items.filter { $0.kind == .camera && byId[$0.id]?.isLocal != true }.map(\.id))
        let speaker = choice.pick.update(speaking: speaking, candidates: cams, now: now())
        let focusKey = choice.focusKey.flatMap { k in natural.items.contains { $0.key == k } ? k : nil }
        let plan = StageLayout.plan(people, userMode: choice.userMode, focusKey: focusKey, speaker: speaker, order: stable, lastWatched: choice.lastWatched)
        let pip = pipItem(plan, tiles)
        let wants = StageLayout.quality(plan, page: page, stripVisible: stripVisible, background: inPip, pip: pip)
        Group {
            switch plan.mode {
            case .roster: RosterStageView(call: call, tiles: tiles, extras: extras, landscape: landscape, onMenu: onMenu)
            case .grid: grid(plan, byId)
            case .focus: focus(plan, byId)
            }
        }
        .onAppear { publish(plan, wants, pip, focusKey) }
        // ONE onChange over everything that is published, and its closure parameter (never the captured values): with separate
        // `onChange(of: wants)` / `onChange(of: plan)` the second handler published its NEW plan with the OLD wants (seen on the
        // simulator: focus plan [Share, Camera] published with the previous grid's [Camera: high]), so the stage's share was
        // missing from the plan the SFU got and fell through to the PiP default.
        .onChange(of: StagePublication(plan: plan, wants: wants, pip: pip, focusKey: focusKey)) { p in publish(p.plan, p.wants, p.pip, p.focusKey) }
    }

    private func publish(_ plan: StageLayout.Plan, _ wants: [String: StageLayout.Quality], _ pip: String?, _ focusKey: String?) {
        DispatchQueue.main.async {
            choice.plan = plan
            choice.wants = wants
            if focusKey == nil && choice.focusKey != nil { choice.focusKey = nil }
            if !choice.holdsPlan { call.setVideoPlan(wants) }
            call.stageMain = pip
        }
    }

    private func pipItem(_ plan: StageLayout.Plan, _ tiles: [CallRoom.Tile]) -> String? {
        if let m = plan.main, m.isVideo { return m.key }
        if let s = plan.items.first(where: { $0.kind == .share }) { return s.key }
        guard let cam = tiles.filter({ !$0.isLocal && $0.camera != nil }).max(by: { $0.lastSpokeAt < $1.lastSpokeAt }) else { return nil }
        return StageLayout.key(cam.id, .camera)
    }

    @ViewBuilder private func item(_ it: StageLayout.Item, _ byId: [String: CallRoom.Tile], large: Bool, focused: Bool, tapOverride: (() -> Void)? = nil) -> some View {
        if let base = byId[it.id] {
            if it.kind == .shareGate {
                ShareGateCard(call: call, tile: base, large: large, onLongPress: { onMenu(base) })
            } else {
                ParticipantTile(tile: base.forItem(it.kind), extras: extras(base), large: large, focused: focused,
                                onTap: tapOverride ?? { onItemTap(base, it.kind) }, onLongPress: { onMenu(base) },
                                onFullscreen: { onFullscreen(base, it.kind) })
            }
        }
    }

    @ViewBuilder private func grid(_ plan: StageLayout.Plan, _ byId: [String: CallRoom.Tile]) -> some View {
        let audio = plan.audio.compactMap { byId[$0] }
        VStack(spacing: 8) {
            TabView(selection: $page) {
                ForEach(0 ..< plan.pages, id: \.self) { p in
                    gridPage(plan.page(p), byId).tag(p)
                }
            }
            .tabViewStyle(.page(indexDisplayMode: .never))
            if plan.pages > 1 {
                HStack(spacing: 6) {
                    ForEach(0 ..< plan.pages, id: \.self) { i in Circle().fill(i == page ? ClDark.Colors.lume : Color.white.opacity(0.3)).frame(width: i == page ? 8 : 6, height: i == page ? 8 : 6) }
                    ClText("\(page + 1) / \(plan.pages)", CallLook.timer, color: ClDark.Colors.muted)
                }
                .frame(height: 28)
                .accessibilityElement(children: .ignore).accessibilityLabel("Page \(page + 1) of \(plan.pages). Swipe for more")
            }
            if !audio.isEmpty { AudioRowView(audio: audio, extras: extras, compact: landscape, onPeople: onPeople, onMenu: onMenu) }
        }
    }

    @ViewBuilder private func gridPage(_ slice: [StageLayout.Item], _ byId: [String: CallRoom.Tile]) -> some View {
        let shape = StageLayout.gridShape(slice.count, landscape: landscape)
        let rows: [[StageLayout.Item]] = stride(from: 0, to: slice.count, by: shape.cols).map { Array(slice[$0 ..< min($0 + shape.cols, slice.count)]) }
        VStack(spacing: 8) {
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(spacing: 8) {
                    ForEach(row, id: \.key) { it in item(it, byId, large: slice.count <= 2, focused: false).frame(maxWidth: .infinity, maxHeight: .infinity) }
                    if landscape { ForEach(0 ..< (shape.cols - row.count), id: \.self) { _ in Color.clear.frame(maxWidth: .infinity) } }
                }
            }
        }
    }

    @ViewBuilder private func focus(_ plan: StageLayout.Plan, _ byId: [String: CallRoom.Tile]) -> some View {
        if let main = plan.main {
            let audio = plan.audio.compactMap { byId[$0] }
            if landscape {
                HStack(spacing: 8) {
                    item(main, byId, large: true, focused: true, tapOverride: onChrome).frame(maxWidth: .infinity, maxHeight: .infinity)
                    ScrollView(.vertical, showsIndicators: false) {
                        LazyVStack(spacing: 8) {
                            ForEach(plan.strip, id: \.key) { it in item(it, byId, large: false, focused: false).frame(height: 96) }
                            ForEach(audio) { t in StripPersonView(tile: t, extras: extras(t)) { onMenu(t) }.frame(height: 64) }
                        }
                    }
                    .frame(width: 156)
                }
            } else {
              GeometryReader { geo in
                // Portrait (Android twin): the focused share takes the height its picture needs; when that leaves >= 200 pt, the rest
                // of the call is a 2-column grid under it instead of a thin strip.
                let aspect: CGFloat? = main.kind == .share ? (byId[main.id]?.videoAspect ?? 16.0 / 9.0) : nil
                let natural = aspect.map { geo.size.width / $0 + 8 } ?? geo.size.height
                let leftover = geo.size.height - natural - 8
                let hasRest = !plan.strip.isEmpty || !audio.isEmpty
                if hasRest && leftover >= 200 {
                    let rowH = min(170, max(96, (leftover - 8) / 2))
                    VStack(spacing: 8) {
                        item(main, byId, large: true, focused: true, tapOverride: onChrome).frame(height: natural)
                        ScrollView {
                            LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 8) {
                                ForEach(plan.strip, id: \.key) { it in item(it, byId, large: false, focused: false).frame(height: rowH) }
                                ForEach(audio) { t in StripPersonView(tile: t, extras: extras(t)) { onMenu(t) }.frame(height: 64) }
                            }
                        }
                    }
                } else {
                VStack(spacing: 8) {
                    item(main, byId, large: true, focused: true, tapOverride: onChrome).frame(maxWidth: .infinity, maxHeight: .infinity)
                    ScrollView(.horizontal, showsIndicators: false) {
                        LazyHStack(spacing: 8) {
                            ForEach(plan.strip, id: \.key) { it in item(it, byId, large: false, focused: false).frame(width: 140) }
                            ForEach(audio) { t in StripPersonView(tile: t, extras: extras(t)) { onMenu(t) }.frame(width: 76) }
                        }
                    }
                    .frame(height: 104)
                }
                }
              }
            }
        }
    }
}

/// Desktop ScreenShareGate as a stage card: a big Watch button (it used to be a pill over a face, or nothing in a big call).
struct ShareGateCard: View {
    @ObservedObject var call: CallRoom
    let tile: CallRoom.Tile
    let large: Bool
    let onLongPress: () -> Void
    var body: some View {
        GeometryReader { geo in
            let tiny = geo.size.height < 110 || geo.size.width < 120
            VStack(spacing: tiny ? 4 : 10) {
                if !tiny { ClIconView(icon: .screenShare, size: large ? 34 : 24, color: ClDark.Colors.lume) }
                ClText(tiny ? tile.name : "\(tile.name) is sharing their screen", CallLook.timer, color: ClDark.Colors.text, lines: 2)
                HStack(spacing: 6) {
                    ClIconView(icon: .eye, size: 15, color: ClDark.Colors.onLume)
                    ClText("Watch", CallLook.timer, color: ClDark.Colors.onLume)
                }
                .padding(.horizontal, tiny ? 12 : 20).frame(minHeight: tiny ? 32 : 44)
                .background(ClDark.Colors.lume, in: Capsule())
            }
            .frame(width: geo.size.width, height: geo.size.height)
        }
        .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).stroke(ClDark.Colors.lume.opacity(0.45), lineWidth: 1.5))
        .contentShape(Rectangle())
        .onTapGesture { call.watchShare(tile.id) }
        .onLongPressGesture { onLongPress() }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(tile.name) is sharing their screen. Watch")
        .accessibilityAddTraits(.isButton)
    }
}

/// Nobody on camera, nothing shared: the call screen is the list of people (stable order, speaking lit in place).
struct RosterStageView: View {
    @ObservedObject var call: CallRoom
    let tiles: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let landscape: Bool
    let onMenu: (CallRoom.Tile) -> Void
    var body: some View {
        let sorted = rosterOrder(tiles)
        let roomy = sorted.count <= 3 && !landscape
        ScrollView {
            if landscape {
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 8), GridItem(.flexible(), spacing: 8)], spacing: 6) {
                    ForEach(sorted) { t in RosterRowView(tile: t, extras: extras(t), roomy: false) { onMenu(t) } }
                }
            } else {
                LazyVStack(spacing: roomy ? 10 : 6) {
                    ForEach(sorted) { t in RosterRowView(tile: t, extras: extras(t), roomy: roomy) { onMenu(t) } }
                }
            }
        }
    }
}

struct RosterRowView: View {
    let tile: CallRoom.Tile
    let extras: TileExtras
    let roomy: Bool
    let onTap: () -> Void
    var body: some View {
        let t = tile, m = extras.member
        let muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
        let deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
        let serverMod = m?.serverMuted == true || m?.serverDeafened == true || t.serverMutedAudio || t.serverDeafened
        let speaking = t.speaking && !muted && !deaf
        // calls-ux-2 (owner L1): no "Speaking" / "Muted" words, no row tint — the thin ring and the red badge say it.
        let status: String? = t.sharing ? (t.isLocal ? "Sharing your screen" : "Sharing their screen") : t.videoHidden ? "Video hidden" : nil
        let name = t.isLocal ? (t.name.isEmpty || t.name == t.id ? "You" : "\(t.name) (you)") : t.name
        Button(action: onTap) {
            HStack(spacing: 14) {
                ZStack(alignment: .bottomTrailing) {
                    SpeakingAvatar(userId: t.id, name: t.name, size: roomy ? 64 : 44, speaking: speaking, dimmed: muted || deaf, glow: roomy ? 8 : 5)
                    if muted || deaf {
                        ClIconView(icon: deaf ? .headphonesOff : .micOff, size: roomy ? 11 : 9, color: .white)
                            .frame(width: roomy ? 22 : 18, height: roomy ? 22 : 18)
                            .background(serverMod ? CallLook.serverRed : ClDark.Colors.flash, in: Circle())
                            .overlay(Circle().stroke(ClDark.Colors.abyss, lineWidth: 2))
                    }
                }
                VStack(alignment: .leading, spacing: 2) {
                    ClText(name, Cl.Roles.rowTitle, color: extras.nameColor ?? ClDark.Colors.text, lines: 1)
                    if let status { ClText(status, Cl.Roles.caption, color: ClDark.Colors.muted, lines: 1) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 8) {
                    if t.moderated { ClIconView(icon: .shield, size: 15, color: CallLook.serverRed) }
                    if t.sharing { ClIconView(icon: .screenShare, size: 15, color: t.shareGate ? ClDark.Colors.lume : ClDark.Colors.muted) }
                }
            }
            .padding(.horizontal, 14).padding(.vertical, 8).frame(minHeight: roomy ? 88 : 64)
            .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(name + (speaking ? ", speaking" : "") + (deaf ? ", deafened" : muted ? ", muted" : "") + (status.map { ", \($0)" } ?? ""))
        .accessibilityHint("Options")
    }
}

struct StripPersonView: View {
    let tile: CallRoom.Tile
    let extras: TileExtras
    let onTap: () -> Void
    var body: some View {
        let t = tile, m = extras.member
        let muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
        let deaf = m?.deafened == true || m?.serverDeafened == true || t.deafened || t.serverDeafened
        Button(action: onTap) {
            VStack(spacing: 4) {
                SpeakingAvatar(userId: t.id, name: t.name, size: 40, speaking: t.speaking && !muted && !deaf, dimmed: muted || deaf, glow: 4)
                ClText(t.isLocal ? "You" : t.name, CallLook.timer, color: extras.nameColor ?? CallLook.cardText, lines: 1)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel((t.isLocal ? "You" : t.name) + (deaf ? ", deafened" : muted ? ", muted" : ""))
    }
}

struct AudioRowView: View {
    let audio: [CallRoom.Tile]
    let extras: (CallRoom.Tile) -> TileExtras
    let compact: Bool
    let onPeople: () -> Void
    let onMenu: (CallRoom.Tile) -> Void
    var body: some View {
        let av: CGFloat = compact ? 32 : 40
        HStack(spacing: 0) {
            ScrollView(.horizontal, showsIndicators: false) {
                LazyHStack(spacing: 2) {
                    ForEach(audio) { t in
                        let m = extras(t).member
                        let muted = t.micMuted || m?.muted == true || m?.serverMuted == true || t.serverMutedAudio
                        Button { onMenu(t) } label: {
                            SpeakingAvatar(userId: t.id, name: t.name, size: av, speaking: t.speaking && !muted, dimmed: muted, glow: 4).frame(width: av + 12, height: av + 12)
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel((t.isLocal ? "You" : t.name) + (muted ? ", muted" : ""))
                    }
                }
                .padding(.leading, 6)
            }
            Button(action: onPeople) {
                HStack(spacing: 3) { ClIconView(icon: .users, size: 15, color: ClDark.Colors.muted); ClText("\(audio.count)", CallLook.timer, color: ClDark.Colors.muted) }
                    .frame(width: 48, height: 48)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(audio.count) without video. Show everyone")
        }
        .frame(height: compact ? 52 : 64)
        .background(ClDark.Colors.deep, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
    }
}

/// Grid | Focus on the call page itself (it was buried in More).
struct LayoutSwitchView: View {
    let mode: StageLayout.Mode
    let onGrid: () -> Void
    let onFocus: () -> Void
    var body: some View {
        HStack(spacing: 0) {
            seg(.grid, "Grid layout", mode == .grid, onGrid)
            seg(.expand, "Focus layout", mode == .focus, onFocus)
        }
        .padding(2).background(Color.white.opacity(0.06), in: Capsule())
    }
    private func seg(_ icon: ClIcon, _ label: String, _ on: Bool, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            ClIconView(icon: icon, size: 18, color: on ? ClDark.Colors.text : ClDark.Colors.muted)
                .frame(width: 44, height: 44).background(on ? Color.white.opacity(0.14) : .clear, in: Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityAddTraits(on ? [.isButton, .isSelected] : .isButton)
    }
}
