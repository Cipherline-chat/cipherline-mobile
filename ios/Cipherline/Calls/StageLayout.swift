import Foundation

/// The in-call layout decision — twin of Android `calls/StageLayout.kt` (docs/design/call-layouts.md).
/// Nobody on camera and no share -> Roster (the people list IS the call screen); any video -> Grid or
/// Focus. A person is up to two items (camera + share); an unwatched share is a Watch card, never just
/// an avatar. Also decides what each item RECEIVES: low layer for thumbnails / dense grids, high only
/// for the focused item, nothing off screen.
enum StageLayout {
    enum Mode { case roster, grid, focus }
    enum Kind: String { case camera = "Camera", share = "Share", shareGate = "ShareGate" }
    enum Quality: Int, Comparable { case off = 0, low, medium, high
        static func < (a: Quality, b: Quality) -> Bool { a.rawValue < b.rawValue }
    }
    enum UserMode { case auto, grid, focus }

    struct Person { let id: String; let isLocal: Bool; let camera: Bool; var shareWatched = false; var shareUnwatched = false }

    struct Item: Hashable { let id: String; let kind: Kind
        var key: String { StageLayout.key(id, kind) }
        var isVideo: Bool { kind != .shareGate }
    }

    static func key(_ id: String, _ kind: Kind) -> String { "\(id)|\(kind.rawValue)" }
    static let page = 6

    struct Plan: Equatable {
        let mode: Mode
        let items: [Item]
        let audio: [String]
        let floatSelf: Bool
        var main: Item? = nil
        var pages: Int { mode == .grid ? max(1, (items.count + StageLayout.page - 1) / StageLayout.page) : 1 }
        func page(_ i: Int) -> [Item] { Array(items.dropFirst(i * StageLayout.page).prefix(StageLayout.page)) }
        var strip: [Item] { mode == .focus ? items.filter { $0 != main } : [] }
    }

    static func plan(_ people: [Person], userMode: UserMode = .auto, focusKey: String? = nil, speaker: String? = nil, order: [String] = [], lastWatched: String? = nil) -> Plan {
        let remotes = people.filter { !$0.isLocal }
        let me = people.first { $0.isLocal }
        // ios-call-2 (owner 2026-11-20): no floating self-view anywhere. Your camera is an ordinary tile: in the grid like every
        // other camera, and in Focus the FIRST tile of the strip, right under (portrait) / beside (landscape) the focused picture.
        let floatSelf = false
        var natural: [Item] = []
        for p in remotes { if p.shareWatched { natural.append(Item(id: p.id, kind: .share)) } else if p.shareUnwatched { natural.append(Item(id: p.id, kind: .shareGate)) } }
        for p in remotes where p.camera { natural.append(Item(id: p.id, kind: .camera)) }
        let selfItem = me.flatMap { $0.camera ? Item(id: $0.id, kind: .camera) : nil }
        if let selfItem { natural.append(selfItem) }
        let byKey = Dictionary(natural.map { ($0.key, $0) }, uniquingKeysWith: { a, _ in a })
        let items = order.compactMap { byKey[$0] } + natural.filter { !order.contains($0.key) }
        let onStage = Set(items.map(\.id))
        var audio: [String] = []
        if let me, !onStage.contains(me.id) { audio.append(me.id) }
        audio += remotes.filter { !onStage.contains($0.id) }.map(\.id)
        if items.isEmpty { return Plan(mode: .roster, items: [], audio: audio, floatSelf: floatSelf) }
        let watched = items.filter { $0.kind == .share }
        let chosen = focusKey.flatMap { byKey[$0] }
        let focus: Bool
        if chosen != nil { focus = true } else {
            switch userMode { case .grid: focus = false; case .focus: focus = true; case .auto: focus = !watched.isEmpty }
        }
        if !focus || items.count + audio.count <= 1 {
            // ios-verify-fixes #4 (verifier: "my slot is a thin strip with avatar and a 1 count, no You label"): in the GRID you are
            // always a full tile labelled You, camera on or off (camera off = your avatar tile, like a remote camera-off person on
            // desktop's grid). It takes your camera's slot: the last one of the first page. Focus keeps the audio-strip rule.
            if let me, !onStage.contains(me.id) {
                var withMe = items
                withMe.insert(Item(id: me.id, kind: .camera), at: min(StageLayout.page - 1, withMe.count))
                return Plan(mode: .grid, items: withMe, audio: audio.filter { $0 != me.id }, floatSelf: floatSelf)
            }
            return Plan(mode: .grid, items: items, audio: audio, floatSelf: floatSelf)
        }
        let main = chosen
            ?? watched.first(where: { $0.id == lastWatched }) ?? watched.first
            ?? items.first(where: { $0.kind == .shareGate })
            ?? items.first(where: { $0.kind == .camera && $0.id == speaker })
            ?? items.first(where: { it in it.kind == .camera && !(people.first { $0.id == it.id }?.isLocal ?? false) })
            ?? items[0]
        // Strip order: your own camera first (directly under the focused picture), then the presenter's camera next to their
        // share, then everyone else in the stable order.
        let rest = items.filter { $0 != main }
        let mine = rest.filter { $0 == selfItem }
        let presenter = rest.filter { main.kind == .share && $0.id == main.id && $0 != selfItem }
        let others = rest.filter { $0 != selfItem && !(main.kind == .share && $0.id == main.id) }
        return Plan(mode: .focus, items: [main] + mine + presenter + others, audio: audio, floatSelf: floatSelf, main: main)
    }

    static func gridShape(_ n: Int, landscape: Bool) -> (cols: Int, rows: Int) {
        switch n {
        case ...1: return (1, 1)
        case 2: return landscape ? (2, 1) : (1, 2)
        case 3: return landscape ? (3, 1) : (2, 2)
        case 4: return (2, 2)
        default: return landscape ? (3, 2) : (2, 3)
        }
    }

    static func incomingMode(_ q: Quality, _ mode: String) -> Quality {
        switch mode {
        case "reduced": return q == .medium ? .low : q
        case "datasaver": return q == .high ? .medium : q == .medium ? .low : q
        default: return q
        }
    }

    static func quality(_ plan: Plan, page: Int = 0, stripVisible: Set<String>? = nil, fullscreen: String? = nil, neighbours: Set<String> = [], background: Bool = false, pip: String? = nil) -> [String: Quality] {
        var out: [String: Quality] = [:]
        // A visible SHARE does not ask for a camera-style layer (Android twin, calls-4; desktop pickShareLayer). Fullscreen and
        // PiP keep the FULL layer (reading text needs every pixel / the PiP window is not measured). On the stage it asks
        // .medium = "the picture as shown": CallRoom tells the SFU the on-screen size and the SFU sends the sharer's lighter
        // copy unless the view needs more (ShareLayerPick). An off-screen neighbour share takes the lighter copy outright.
        // The copy can be switched off by the sharer (a frozen picture): CallRoom lifts such a share to the full layer (ShareQuiet).
        func put(_ k: String, _ q0: Quality, shareFull: Bool = false, shareLow: Bool = false) {
            let q: Quality = q0 != .off && k.hasSuffix("|Share") ? (shareFull ? .high : shareLow ? .low : .medium) : q0
            if q > (out[k] ?? .off) { out[k] = q }
        }
        if background { if let pip { put(pip, .low, shareFull: true) }; return out }
        if let fullscreen { put(fullscreen, .high, shareFull: true); neighbours.forEach { put($0, .low, shareLow: true) }; return out }
        switch plan.mode {
        case .roster: break
        case .grid:
            let pg = plan.page(min(max(0, page), plan.pages - 1))
            let q: Quality = pg.count == 1 ? .high : pg.count == 2 ? .medium : .low
            for i in pg where i.isVideo { put(i.key, q) }
        case .focus:
            if let m = plan.main, m.isVideo { put(m.key, .high) }
            for i in plan.strip where i.isVideo && (stripVisible?.contains(i.key) ?? true) { put(i.key, .low) }
        }
        return out
    }
}

/// Stable grid order with one-swap speaker promotion (twin of Android `StableOrder`).
final class StableOrder {
    private let holdMs: Int64, cooldownMs: Int64
    private var order: [String] = []
    private var lastSwap: Int64 = .min / 2
    private var talkingSince: [String: Int64] = [:]
    init(holdMs: Int64 = 1_500, cooldownMs: Int64 = 5_000) { self.holdMs = holdMs; self.cooldownMs = cooldownMs }

    func update(_ items: [StageLayout.Item], speaking: Set<String>, spoke: [String: Int64], now: Int64, selfKey: String? = nil) -> [String] {
        let keys = items.map(\.key)
        let keySet = Set(keys)
        order.removeAll { !keySet.contains($0) }
        for k in keys where !order.contains(k) {
            if k.hasSuffix("|Camera") { order.append(k) } else { order.insert(k, at: order.firstIndex { $0.hasSuffix("|Camera") } ?? order.count) }
        }
        if let s = selfKey, let i = order.firstIndex(of: s) { order.remove(at: i); order.insert(s, at: min(StageLayout.page - 1, order.count)) }
        for id in talkingSince.keys where !speaking.contains(id) { talkingSince[id] = nil }
        for id in speaking where talkingSince[id] == nil { talkingSince[id] = now }
        if order.count > StageLayout.page && now - lastSwap >= cooldownMs {
            let page1 = Array(order.prefix(StageLayout.page))
            if let cand = speaking.filter({ now - (talkingSince[$0] ?? now) >= holdMs }).map({ StageLayout.key($0, .camera) }).first(where: { order.contains($0) && !page1.contains($0) }),
               let victim = page1.filter({ $0.hasSuffix("|Camera") && $0 != selfKey && !speaking.contains(String($0.split(separator: "|")[0])) })
                .min(by: { (spoke[String($0.split(separator: "|")[0])] ?? 0) < (spoke[String($1.split(separator: "|")[0])] ?? 0) }),
               let a = order.firstIndex(of: victim), let b = order.firstIndex(of: cand) {
                order.swapAt(a, b); lastSwap = now
            }
        }
        return order
    }
}

/// Active speaker with hysteresis (twin of Android `SpeakerPick`).
final class SpeakerPick {
    private let holdMs: Int64, minShowMs: Int64
    private(set) var current: String?
    private var since: Int64 = .min / 2
    private var talking: [String: Int64] = [:]
    init(holdMs: Int64 = 1_200, minShowMs: Int64 = 3_000) { self.holdMs = holdMs; self.minShowMs = minShowMs }

    func update(speaking: Set<String>, candidates: Set<String>, now: Int64) -> String? {
        for id in talking.keys where !speaking.contains(id) { talking[id] = nil }
        for id in speaking where talking[id] == nil { talking[id] = now }
        if let c = current, !candidates.contains(c) { current = nil }
        let ready = speaking.filter { candidates.contains($0) && now - (talking[$0] ?? now) >= holdMs }
        if current == nil {
            current = ready.min { (talking[$0] ?? now) < (talking[$1] ?? now) } ?? candidates.sorted().first
            since = now
        } else if let c = current, !speaking.contains(c), !ready.isEmpty, now - since >= minShowMs {
            current = ready.min { (talking[$0] ?? now) < (talking[$1] ?? now) }; since = now
        }
        return current
    }
}
