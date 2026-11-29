import SwiftUI
import UIKit

// The server rail (owner 2026-11-15) — the twin of Android `ui/ServerRail.kt`. The swaying mark at
// the top made way for an Edit button, which went too (2026-11-16: "you can tap and hold anyway to
// move stuff around"); a folder's rename / colour / ungroup opens on a hold of its tile. The model is the core's (`rail.rs` = desktop
// `serverFolders.ts`): servers and FOLDERS interleaved in one order. A folder opens IN the rail
// (tap to expand / collapse, remembered on this device) instead of desktop's popover, so its servers
// are rows you can drag. The dnd keys are desktop's (`srv:` / `fld:` / `fsrv:`) and a finished drag
// goes through the core's `resolveRailDrop` + `applyRailDrop` port (`railApplyDrop`).
//
// Hold a tile and drag: over a tile's top / bottom quarter a line
// shows where it lands; resting on the MIDDLE of a server or a folder for desktop's 450 ms dwell arms
// a merge (the target rings) = make a folder / put it in that folder. A hold without moving opens the
// tile's menu. Near the rail's edges it scrolls. VoiceOver gets Move up / Move down / folder actions.
//
// The top (rail-banner lane, 2026-11-16): the open server's banner runs across the rail too
// (ServersView draws it) and fades into the rail's background; the tiles themselves do not fade
// (owner 2026-11-16). iOS uses real gradients here (the GPU crash
// that forced stepped bands on Android is an Android-emulator thing). Written blind.

/// Twin of Android `RailTop`, in points from the rail's top (the safe-area top).
struct RailTop: Equatable {
    var solid: CGFloat
    var fade: CGFloat
    var listTop: CGFloat
    var banner: Bool
}

private let tileSize: CGFloat = 46, gap: CGFloat = 6, step: CGFloat = 52, pad: CGFloat = 6, railW: CGFloat = 66
private let expandedKey = "rail.expanded_folders"
/// The rail panel's one shape: fill, clip and outline (ios-profile item 4).
let railPanelRadius: CGFloat = 16
let railPanelShape = RoundedRectangle(cornerRadius: railPanelRadius, style: .continuous)
private let mergeDwell: TimeInterval = 0.45
private let edgeFraction: CGFloat = 0.25

enum RailRow: Identifiable {
    case top(ServerFfi)
    case head(RailItemFfi, open: Bool)
    case member(RailItemFfi, ServerFfi, last: Bool)
    var key: String {
        switch self {
        case let .top(s): return "srv:" + s.serverId
        case let .head(f, _): return "fld:" + f.id
        case let .member(_, s, _): return "fsrv:" + s.serverId
        }
    }
    var id: String { key }
}

private struct RailTarget: Equatable {
    var overKey: String?
    var after: Bool
    var merge: Bool
    var lineIndex: Int?
    var lineAfter: Bool
}

struct ServerRailPane: View {
    let servers: [ServerFfi]
    let items: [RailItemFfi]
    let selectedId: String?
    let bottom: CGFloat
    var top = RailTop(solid: 0, fade: 8, listTop: 4, banner: false)
    let onSelect: (String) -> Void
    let onPlus: () -> Void
    let onMenu: (ServerFfi) -> Void
    let onFolder: (String) -> Void
    let onChanged: () -> Void
    /// The hold opened the tile's menu; moving past the slop closes it again (a drag, not a menu).
    var onMenuCancel: () -> Void = {}
    @StateObject private var presence = CallPresenceModel()
    @ClReduceMotion private var reduce
    @State private var expanded: Set<String> = Set((Core.shared.engine.setting(key: expandedKey) ?? "").split(separator: "\n").map(String.init))
    @State private var dragKey: String?
    @State private var dragY: CGFloat = 0      // pointer, in the rows' coordinate space
    @State private var grabDy: CGFloat = 0
    @State private var moved = false
    @State private var target: RailTarget?
    @State private var armedKey: String?
    @State private var dwellTask: Task<Void, Never>?
    @State private var viewportTop: CGFloat = 0   // rows' origin, in the scroll viewport
    @State private var viewportH: CGFloat = 0
    /// Where a hold-drag started, in rows space (the row's offset + the finger's y on the tile); content travel is added to it.
    @State private var holdStartY: CGFloat = 0

    private var byId: [String: ServerFfi] { Dictionary(uniqueKeysWithValues: servers.map { ($0.serverId, $0) }) }

    private var rows: [RailRow] {
        let ids = byId
        let draggingFolder = dragKey.flatMap { $0.hasPrefix("fld:") ? String($0.dropFirst(4)) : nil }
        var src = items.filter { $0.kind == "folder" || ids[$0.id] != nil }
        if src.isEmpty { src = servers.map { RailItemFfi(kind: "server", id: $0.serverId, key: "srv:" + $0.serverId, name: "", color: nil, serverIds: [], badgeCount: 0, badgeQuiet: false) } }
        var out: [RailRow] = []
        for it in src {
            if it.kind == "folder" {
                let members = it.serverIds.compactMap { ids[$0] }
                let open = expanded.contains(it.id) && it.id != draggingFolder
                out.append(.head(it, open: open))
                if open { for (i, s) in members.enumerated() { out.append(.member(it, s, last: i == members.count - 1)) } }
            } else if let s = ids[it.id] { out.append(.top(s)) }
        }
        return out
    }

    var body: some View {
        let rs = rows
        let live = presence.liveServers
        let sel = rs.firstIndex { r in
            switch r {
            case let .top(s): return s.serverId == selectedId
            case let .member(_, s, _): return s.serverId == selectedId
            case let .head(f, open): return !open && f.serverIds.contains(selectedId ?? "")
            }
        }
        ScrollViewReader { proxy in
            ScrollView(showsIndicators: false) {
                VStack(spacing: 12) {
                    if !rs.isEmpty {
                        ZStack(alignment: .topLeading) {
                            ForEach(Array(rs.enumerated()), id: \.element.key) { i, r in
                                if case let .head(f, open) = r, open {
                                    let n = rs[(i + 1)...].prefix { if case let .member(mf, _, _) = $0 { return mf.id == f.id } else { return false } }.count
                                    RoundedRectangle(cornerRadius: Cl.Radii.md + 3).fill(railFolderTint(f.color).opacity(0.12))
                                        .overlay(RoundedRectangle(cornerRadius: Cl.Radii.md + 3).strokeBorder(railFolderTint(f.color).opacity(0.35), lineWidth: 1))
                                        .frame(width: tileSize + 6, height: CGFloat(n + 1) * step - gap + 6)
                                        .offset(x: -3, y: CGFloat(i) * step - 3)
                                }
                            }
                            // The selection blob (owner 2026-11-16): desktop's membrane — the top and bottom
                            // edges chase the selected tile on separate springs, so it stretches in flight.
                            SelectionBlob(index: sel ?? 0, hidden: sel == nil || dragKey != nil)
                            ForEach(Array(rs.enumerated()), id: \.element.key) { i, r in
                                tile(r, live: live)
                                    .frame(width: tileSize, height: tileSize)
                                    // ios-chrome-pass C: UIKit hold-then-drag + tap (HoldDrag): a SwiftUI long-press/drag here held
                                    // back the rail's own scroll whenever the finger landed on a tile. It sits BEFORE `.offset`, so
                                    // it travels with its tile (an overlay after `.offset` is laid out at the un-offset place).
                                    .overlay(HoldDrag(onTap: { tapAction(r) },
                                                      onBegan: { p in holdBegan(r, index: i, local: p) },
                                                      onMoved: { c, sc in holdMoved(r, content: c, screen: sc, proxy: proxy) },
                                                      onEnded: { cancelled in holdEnded(cancelled) })
                                        .accessibilityHidden(true))
                                    .scaleEffect(armedKey == r.key ? 1.12 : (target?.merge == true && target?.overKey == r.key ? 1.04 : 1))
                                    .overlay(RoundedRectangle(cornerRadius: Cl.Radii.md + 2).strokeBorder(Cl.Colors.lume, lineWidth: armedKey == r.key ? 2 : 0))
                                    .opacity(dragKey == r.key ? 0.25 : 1)
                                    .offset(y: CGFloat(i) * step)
                                    .id(r.key)
                                    .accessibilityActions { a11yActions(r) }
                            }
                            // The tile in your hand.
                            if let k = dragKey, let r = rs.first(where: { $0.key == k }) {
                                tile(r, live: [])
                                    .frame(width: tileSize, height: tileSize)
                                    .scaleEffect(1.1).shadow(color: .black.opacity(0.5), radius: 10)
                                    .offset(y: dragY - grabDy)
                                    .allowsHitTesting(false)
                            }
                            if let t = target, dragKey != nil, !t.merge, let li = t.lineIndex {
                                Capsule().fill(Cl.Colors.lume).frame(width: tileSize + 8, height: 4).shadow(radius: 2)
                                    .offset(x: -4, y: CGFloat(li) * step + (t.lineAfter ? tileSize + gap / 2 : -gap / 2) - 1.5)
                            }
                        }
                        .frame(width: tileSize, height: CGFloat(rs.count) * step - gap, alignment: .topLeading)
                        .coordinateSpace(name: "railRows")
                        .background(GeometryReader { g in Color.clear.preference(key: RailRowsTop.self, value: g.frame(in: .named("railViewport")).minY) })
                        .animation(reduce ? nil : .spring(response: 0.32, dampingFraction: 0.8), value: rs.map(\.key))
                        .animation(reduce ? nil : .spring(response: 0.35, dampingFraction: 0.72), value: sel)
                        .padding(.horizontal, pad)
                    }
                    Button(action: onPlus) {
                        ClIconView(icon: .plus, size: 20, color: Cl.Colors.lume)
                            .frame(width: tileSize, height: tileSize).background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: Cl.Radii.md))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Join or create a server")
                }
                .padding(.vertical, pad)
                // ios-profile item 5: the panel runs to the bottom of the screen; the tiles and + scroll clear of the nav pill
                // (`bottom`) and of the panel's off-screen bottom corners (`railPanelRadius`).
                .padding(.bottom, bottom + railPanelRadius)
                .frame(width: tileSize + 2 * pad)
            }
            .scrollDisabled(dragKey != nil)
            // ios-chrome-pass C: a drag that starts on the rail must be clearly sideways to page; the thumb's arc scrolls the rail.
            .clPreferVerticalScroll()
            // Owner 2026-11-17: the floating track is FIXED (rounded top corners stay at any scroll);
            // only the tiles scroll inside it, clipped to its shape (blob and folder wells included).
            .frame(width: tileSize + 2 * pad)
            // light-server-chrome (owner 2026-11-21: "light mode has a dark spot at the top of the server rail"): the panel used to
            // carry a hard-coded "sunk lip" — a 2 pt black (0.7) strip along its top edge (and a 0.05 white one along the bottom,
            // now off screen). In Dark it vanished into the near-black panel; in Light / High contrast light / a light custom
            // theme it was a dark crescent inside the cream panel's rounded top. Gone: the panel is ONE themed shape (the `sink`
            // fill + the `border` outline below) from its rounded top to the bottom of the screen. Twin of Android ServerRail.
            // Tiles clip at an inset line `pad` below the panel's top (Android variant B); the panel
            // itself (corners, lip, position) never changes with the scroll offset.
            // ios-120-all: a rectangle CLIP from `pad` down (the frame shrunk by `pad` at the top, clipped, then grown back: same layout)
            // instead of a mask view, which was an offscreen pass over the rail on every scroll frame.
            .padding(.top, -pad).clipped().padding(.top, pad)
            // ios-profile item 4 (owner 2026-11-20: "rounded corners that don't line up with the outline"): the fill, the clip and the
            // outline are ONE shape (`railPanelShape`, continuous corners). Before, the panel colour was the scroll view's own
            // `.background(sink)`, clipped by a circular RoundedRectangle, with a circular stroke: on the simulator the dark fill
            // showed outside the stroke at both top corners with a squarer corner than the outline (dark "ears" over a bright banner;
            // the UIKit-backed scroll view's clip does not follow SwiftUI's circular corner). Now nothing inside paints the panel
            // colour: the panel is this shape's fill behind the clipped tiles, and the outline is `strokeBorder` on the same shape.
            .clipShape(railPanelShape)
            .background(railPanelShape.fill(Cl.Colors.sink).allowsHitTesting(false))
            // Owner 2026-11-17: a 1 pt hairline all round the panel, rounded top included, above the tiles — inside the fill's edge.
            .overlay(railPanelShape.strokeBorder(Cl.Colors.border, lineWidth: 1).allowsHitTesting(false))
            // ios-profile item 5 (owner 2026-11-20: "go all the way down and not stop 7/8 down"): the panel used to END above
            // the nav pill (`.padding(.bottom, bottom)`, the pill's clearance). It now runs past the bottom of the screen by its
            // corner radius, so its bottom corners are off screen: square into the screen edge, like the channel list beside it.
            .padding(.top, top.listTop).padding(.bottom, -railPanelRadius)
            .ignoresSafeArea(edges: .bottom)
            .frame(width: railW, alignment: .top)
            // Owner 2026-11-16: no scroll fade on the tiles — they scroll at full opacity, clipped by
            // the scroll view at the safe-area top (never over the status bar).
            .coordinateSpace(name: "railViewport")
            .background(GeometryReader { g in Color.clear.onAppear { viewportH = g.size.height }.onChange(of: g.size.height) { viewportH = $0 } })
            .onPreferenceChange(RailRowsTop.self) { viewportTop = $0 }
        }
        .frame(width: railW)
        .background(alignment: .top) {
            if top.banner {
                // The banner (drawn behind, by ServersView) shows down to `solid`, then fades into the rail.
                VStack(spacing: 0) {
                    Color.clear.frame(height: top.solid)
                    LinearGradient(stops: Masthead.fadeStops, startPoint: .top, endPoint: .bottom).frame(height: top.fade)
                    Cl.Colors.abyss.ignoresSafeArea(edges: .bottom)
                }
            } else { Cl.Colors.abyss.ignoresSafeArea() }
        }
        .overlay(alignment: .trailing) {
            // The hairline stops where the banner is: the banner runs on across.
            Cl.Colors.border.frame(width: 1 / UIScreen.main.scale).padding(.top, top.banner ? top.solid + top.fade : 0)
        }
        .onChange(of: target) { t in
            dwellTask?.cancel(); armedKey = nil
            guard let t, t.merge, let k = t.overKey else {
                if t?.lineIndex != nil { UISelectionFeedbackGenerator().selectionChanged() }
                return
            }
            dwellTask = Task { @MainActor in
                try? await Task.sleep(nanoseconds: UInt64(mergeDwell * 1_000_000_000))
                if !Task.isCancelled, target?.overKey == k, target?.merge == true {
                    armedKey = k
                    UIImpactFeedbackGenerator(style: .rigid).impactOccurred()
                }
            }
        }
    }

    @ViewBuilder private func tile(_ r: RailRow, live: Set<String>) -> some View {
        switch r {
        case let .top(s): RailServerFace(server: s, icon: tileSize - 6, live: live.contains(s.serverId), folderName: nil) { onSelect(s.serverId) }
        case let .member(f, s, _): RailServerFace(server: s, icon: tileSize - 10, live: live.contains(s.serverId), folderName: f.name) { onSelect(s.serverId) }
        case let .head(f, open): RailFolderFace(folder: f, open: open, byId: byId) {
            setExpanded(expanded.contains(f.id) ? expanded.subtracting([f.id]) : expanded.union([f.id]))
        }
        }
    }

    private func setExpanded(_ next: Set<String>) {
        withAnimation(reduce ? nil : .spring(response: 0.32, dampingFraction: 0.8)) { expanded = next }
        try? Core.shared.engine.setSetting(key: expandedKey, value: next.sorted().joined(separator: "\n"))
    }

    // MARK: drag

    private func tapAction(_ r: RailRow) {
        switch r {
        case let .top(s), let .member(_, s, _): onSelect(s.serverId)
        case let .head(f, _): setExpanded(expanded.contains(f.id) ? expanded.subtracting([f.id]) : expanded.union([f.id]))
        }
    }

    private func holdBegan(_ r: RailRow, index: Int, local: CGPoint) {
        dragKey = r.key; moved = false; target = nil
        holdStartY = CGFloat(index) * step + local.y
        dragY = holdStartY
        grabDy = local.y
        UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        // Owner 2026-11-17: the menu opens at the hold (desktop's right-click list).
        switch r {
        case let .head(f, _): onFolder(f.id)
        case let .top(s), let .member(_, s, _): onMenu(s)
        }
    }

    private func holdMoved(_ r: RailRow, content: CGPoint, screen: CGPoint, proxy: ScrollViewProxy) {
        guard dragKey == r.key else { return }
        dragY = holdStartY + content.y
        if !moved && hypot(screen.x, screen.y) > 8 { moved = true; onMenuCancel() }
        if moved {
            target = computeTarget(r.key, y: dragY)
            autoScroll(proxy)
        }
    }

    private func holdEnded(_ cancelled: Bool) {
        guard dragKey != nil else { return }
        if cancelled || !moved { dragKey = nil; target = nil; armedKey = nil } else { drop() }
    }

    /// Near the viewport's top / bottom edge: bring the next row in.
    private func autoScroll(_ proxy: ScrollViewProxy) {
        let inView = dragY + viewportTop
        let rs = rows
        let i = Int(max(0, dragY) / step)
        // The top edge is where the list becomes visible (under the banner's fade).
        if inView < top.solid + top.fade + 56, i > 0 { withAnimation(.linear(duration: 0.15)) { proxy.scrollTo(rs[i - 1].key, anchor: .top) } }
        else if inView > viewportH - 56 - bottom - railPanelRadius, i + 1 < rs.count { withAnimation(.linear(duration: 0.15)) { proxy.scrollTo(rs[i + 1].key, anchor: .bottom) } }
    }

    private func canMerge(_ active: String, _ over: RailRow) -> Bool {
        guard active.hasPrefix("srv:") || active.hasPrefix("fsrv:") else { return false }
        let aid = String(active.split(separator: ":", maxSplits: 1).last ?? "")
        switch over {
        case let .top(s): return s.serverId != aid
        case let .head(f, _): return !f.serverIds.contains(aid)
        case .member: return false
        }
    }

    private func computeTarget(_ active: String, y: CGFloat) -> RailTarget {
        let rs = rows
        guard !rs.isEmpty else { return RailTarget(overKey: nil, after: false, merge: false, lineIndex: nil, lineAfter: false) }
        let lastTop = rs.lastIndex { if case .member = $0 { return false } else { return true } } ?? 0
        if y < 0 { return RailTarget(overKey: rs[0].key, after: false, merge: false, lineIndex: 0, lineAfter: false) }
        let i = Int(y / step)
        if i >= rs.count { return RailTarget(overKey: rs[lastTop].key, after: true, merge: false, lineIndex: rs.count - 1, lineAfter: true) }
        let row = rs[i]
        if row.key == active { return RailTarget(overKey: nil, after: false, merge: false, lineIndex: nil, lineAfter: false) }
        let rel = min(1.2, max(0, (y - CGFloat(i) * step) / tileSize))
        let zone = rel < edgeFraction ? -1 : (rel > 1 - edgeFraction ? 1 : 0)
        if zone == 0 && canMerge(active, row) { return RailTarget(overKey: row.key, after: false, merge: true, lineIndex: nil, lineAfter: false) }
        let after = zone == 0 ? rel >= 0.5 : zone > 0
        if active.hasPrefix("fld:"), case let .member(f, _, last) = row {
            let head = rs.firstIndex { if case let .head(hf, _) = $0 { return hf.id == f.id } else { return false } } ?? i
            return after && last ? RailTarget(overKey: "fld:" + f.id, after: true, merge: false, lineIndex: i, lineAfter: true)
                : RailTarget(overKey: "fld:" + f.id, after: false, merge: false, lineIndex: head, lineAfter: false)
        }
        if after, case let .head(_, open) = row, open, !active.hasPrefix("fld:"), i + 1 < rs.count, case .member = rs[i + 1] {
            return RailTarget(overKey: rs[i + 1].key, after: false, merge: false, lineIndex: i, lineAfter: true)
        }
        return RailTarget(overKey: row.key, after: after, merge: false, lineIndex: i, lineAfter: after)
    }

    private func drop() {
        guard let active = dragKey else { return }
        let t = target
        let armed = t?.merge == true && armedKey == t?.overKey
        dragKey = nil; target = nil; armedKey = nil
        guard let t, let over = t.overKey, !(t.merge && !armed) else { return }
        let changed = (try? Core.shared.engine.railApplyDrop(activeKey: active, overKey: over, after: t.after, merge: armed)) ?? false
        if changed {
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            if armed && over.hasPrefix("fld:") { setExpanded(expanded.union([String(over.dropFirst(4))])) }
            onChanged()
        }
    }

    @ViewBuilder private func a11yActions(_ r: RailRow) -> some View {
        switch r {
        case let .top(s):
            Button("Move up") { try? Core.shared.engine.railMoveBy(key: r.key, delta: -1); onChanged() }
            Button("Move down") { try? Core.shared.engine.railMoveBy(key: r.key, delta: 1); onChanged() }
            Button("Group or add to a folder") { onMenu(s) }
        case let .member(f, s, _):
            Button("Move up in folder") { try? Core.shared.engine.railMoveInFolder(folderId: f.id, serverId: s.serverId, delta: -1); onChanged() }
            Button("Move down in folder") { try? Core.shared.engine.railMoveInFolder(folderId: f.id, serverId: s.serverId, delta: 1); onChanged() }
            Button("Remove from folder") { try? Core.shared.engine.railRemoveFromFolder(serverId: s.serverId); onChanged() }
            Button("Server options") { onMenu(s) }
        case let .head(f, _):
            Button("Move folder up") { try? Core.shared.engine.railMoveBy(key: r.key, delta: -1); onChanged() }
            Button("Move folder down") { try? Core.shared.engine.railMoveBy(key: r.key, delta: 1); onChanged() }
            Button("Folder options") { onFolder(f.id) }
        }
    }
}

private struct RailRowsTop: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value = nextValue() }
}

private struct RailServerFace: View {
    let server: ServerFfi
    let icon: CGFloat
    let live: Bool
    let folderName: String?
    let onTap: () -> Void
    /// The server whose page is open: VoiceOver says "selected" on its tile (Android: the rail tile says which server is open).
    @Environment(\.currentServerId) private var currentServerId
    var body: some View {
        let unread = Int(server.badgeCount)
        ZStack(alignment: .topTrailing) {
            ServerIconView(serverId: server.serverId, name: server.name, attachment: server.iconAttachment, size: icon)
                .frame(width: tileSize, height: tileSize)
            if live {
                ClIconView(icon: .volume, size: 8, color: Cl.Colors.abyss).frame(width: 14, height: 14)
                    .background(Cl.Colors.ok, in: Circle()).overlay(Circle().strokeBorder(Cl.Colors.sink, lineWidth: 2))
                    .frame(width: tileSize, height: tileSize, alignment: .bottomTrailing)
            }
            if unread > 0 { RailBadgeView(text: unread > 99 ? "99+" : "\(unread)", quiet: server.badgeQuiet) }
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: onTap)
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(currentServerId == server.serverId ? [.isButton, .isSelected] : .isButton)
        .accessibilityLabel("\(server.name)\(folderName.map { ", in folder \($0)" } ?? "")\(unread > 0 ? ", \(unread) unread" : "")\(live ? ", call in progress" : "")")
    }
}

private struct RailBadgeView: View {
    let text: String
    let quiet: Bool
    var body: some View {
        Text(text).font(.custom("Nunito-ExtraBold", fixedSize: 10)).foregroundStyle(Cl.Colors.onFlash)
            .padding(.horizontal, 3).frame(minWidth: 17, minHeight: 17)
            .background(quiet ? Cl.Colors.faint : Cl.Colors.flash, in: Capsule()).overlay(Capsule().strokeBorder(Cl.Colors.sink, lineWidth: 2)).padding(1)
    }
}

/// Closed = a 2x2 of its first servers' icons + one aggregated badge; open = the folder glyph.
private struct RailFolderFace: View {
    let folder: RailItemFfi
    let open: Bool
    let byId: [String: ServerFfi]
    let onTap: () -> Void
    var body: some View {
        let unread = Int(folder.badgeCount)
        let tint = railFolderTint(folder.color)
        let ids = Array(folder.serverIds.prefix(4))
        let pairs: [[String]] = stride(from: 0, to: ids.count, by: 2).map { Array(ids[$0..<min($0 + 2, ids.count)]) }
        ZStack(alignment: .topTrailing) {
            if open {
                ClIconView(icon: .dsFolder, size: 22, color: tint).frame(width: tileSize, height: tileSize)
            } else {
                VStack(spacing: 2) {
                    ForEach(0..<pairs.count, id: \.self) { i in
                        HStack(spacing: 2) {
                            ForEach(pairs[i], id: \.self) { (id: String) in
                                if let s = byId[id] { ServerIconView(serverId: s.serverId, name: s.name, attachment: s.iconAttachment, size: 16, radius: 4) }
                            }
                        }
                    }
                }
                .padding(3).frame(width: tileSize - 6, height: tileSize - 6)
                .background(tint.opacity(0.22), in: RoundedRectangle(cornerRadius: Cl.Radii.sm))
                .overlay(RoundedRectangle(cornerRadius: Cl.Radii.sm).strokeBorder(tint.opacity(0.5), lineWidth: 1))
                .frame(width: tileSize, height: tileSize)
                if unread > 0 { RailBadgeView(text: folder.badgeQuiet ? "•" : (unread > 99 ? "99+" : "\(unread)"), quiet: folder.badgeQuiet) }
            }
        }
        .contentShape(Rectangle())
        .onTapGesture(perform: onTap)
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityLabel("Folder \(folder.name), \(folder.serverIds.count) servers\(unread > 0 && !open ? ", \(unread) unread" : "")")
        .accessibilityValue(open ? "Expanded" : "Collapsed")
        .accessibilityHint(open ? "Collapse" : "Expand")
    }
}


/// Twin of Android `SelectionMembrane` / desktop `railMembrane.ts` (written blind): the nearer edge
/// leads on a stiff critically-damped spring (k 1100 → response ≈ 0.19 s), the farther trails on a
/// loose one (k 260 → ≈ 0.39 s); the gap between them is the stretch, the neck narrows with it.
/// Reduce Motion: it jumps.
private struct SelectionBlob: View {
    let index: Int
    let hidden: Bool
    @ClReduceMotion private var reduce
    @State private var topEdge: CGFloat = -1
    @State private var bottomEdge: CGFloat = -1
    var body: some View {
        let target = CGFloat(index) * step
        let a = topEdge < 0 ? target : topEdge, b = bottomEdge < 0 ? target : bottomEdge
        let top = min(a, b), height = tileSize + abs(a - b)
        let stretch = (height - tileSize) / tileSize
        let width = tileSize * (1 - min(stretch, 1.6) * 0.16)
        RoundedRectangle(cornerRadius: min(Cl.Radii.md + (min(width, height) / 2 - Cl.Radii.md) * min(stretch, 1) * 0.6, min(width, height) / 2))
            .fill(Cl.Colors.lumeTint)
            .overlay(RoundedRectangle(cornerRadius: Cl.Radii.md).strokeBorder(Cl.Colors.lume.opacity(0.45), lineWidth: 1.5).opacity(stretch < 0.05 ? 1 : 0))
            .frame(width: width, height: height)
            .frame(width: tileSize, alignment: .center)
            .offset(y: top)
            .opacity(hidden ? 0 : 1)
            .allowsHitTesting(false)
            .onAppear { topEdge = target; bottomEdge = target }
            .onChange(of: index) { newIndex in
                // Use the closure's value: `index` here is the captured (previous) view value.
                let t = CGFloat(newIndex) * step
                if reduce { topEdge = t; bottomEdge = t; return }
                let down = t > topEdge
                // Moving down the bottom edge leads; moving up the top edge leads.
                withAnimation(.spring(response: down ? 0.39 : 0.19, dampingFraction: 1)) { topEdge = t }
                withAnimation(.spring(response: down ? 0.19 : 0.39, dampingFraction: 1)) { bottomEdge = t }
            }
    }
}
