import SwiftUI

// Achievements, easter eggs and levels (desktop `utils/achievements/*`, AchievementsPanel, AchievementsHost).
// iOS twin of Android ui/AchievementsScreen.kt — WRITTEN BLIND (never compiled). The Rust core counts
// everything; this file draws it, shows the earn toast, feeds the call lifecycle into the tracker and
// mirrors the unlocked ids to the server.

/// The core's view of this account's achievements, refreshed whenever it reports a change.
@MainActor
final class AchState: ObservableObject {
    static let shared = AchState()
    @Published var snap: [String: Any]?
    func reload() {
        guard let d = try? JSONSerialization.jsonObject(with: Data(Core.shared.engine.achSnapshot().utf8)) as? [String: Any] else { return }
        snap = d
    }
}

/// Easter eggs: any surface that fires one calls this; the first find arms the level-up celebration.
@MainActor
enum Eggs {
    static func found(_ id: String) {
        guard Core.shared.engine.achRecordEgg(eggId: id) else { return }
        LevelUp.shared.arm(); AchState.shared.reload()
    }
}

private let tierLabel = ["bronze": "Bronze", "silver": "Silver", "gold": "Gold"]
private let tierRank = ["bronze": 0, "silver": 1, "gold": 2]
private func tierTint(_ t: String) -> Color {
    switch t { case "gold": return Cl.Colors.glow; case "silver": return Color(red: 0.75, green: 0.78, blue: 0.86); default: return Color(red: 0.82, green: 0.54, blue: 0.31) }
}
/// Desktop icon keys -> SF Symbols.
private func symbol(_ icon: String) -> String {
    switch icon {
    case "message": return "bubble.left"; case "mic": return "mic"; case "portrait": return "person.crop.circle"; case "shield": return "checkmark.shield"
    case "timer": return "timer"; case "users": return "person.3"; case "flame": return "flame"; case "server": return "server.rack"
    case "egg": return "oval"; case "calendar": return "calendar"; case "gamepad": return "gamecontroller"; case "moon": return "moon"
    case "ear": return "ear"; case "laptop": return "laptopcomputer"; default: return "trophy"
    }
}
private func fmtProgress(_ cur: Double, _ target: Double, _ unit: String) -> String {
    let c = min(cur, target)
    func n(_ v: Double) -> String { unit == "hours" ? (v < 10 ? String(format: "%.1f", v) : String(Int(v))) : String(Int(v)) }
    let suffix = unit == "hours" ? " h" : unit == "minutes" ? " min" : unit == "days" ? " days" : unit == "people" ? " people" : ""
    return "\(n(c)) / \(n(target))\(suffix)"
}
private func monthLabel(_ m: String) -> String {
    let names = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
    let p = m.split(separator: "-")
    guard p.count == 2, let i = Int(p[1]), (1...12).contains(i) else { return m }
    return "\(names[i - 1]) \(p[0])"
}

// MARK: host (toast + call lifecycle + server mirror)

/// Mounted once at the app root, signed in. Renders the earn toast; also gives the core the account facts
/// its rules read, feeds the call lifecycle into the tracker and mirrors unlocked ids / eggs to the server.
struct AchievementsHost: View {
    @ObservedObject private var core = Core.shared
    @ObservedObject private var calls = CallManager.shared
    @State private var toast: (title: String, message: String, tier: String, seq: Int)?
    @State private var gather: [[String: Any]] = []
    @State private var gatherTask: Task<Void, Never>?
    @State private var pushTask: Task<Void, Never>?
    @State private var seq = 0
    private let bootEnd = Date().addingTimeInterval(6)

    var body: some View {
        ZStack(alignment: .top) {
            Color.clear.allowsHitTesting(false)
            if let t = toast {
                let c = tierTint(t.tier)
                HStack(spacing: 12) {
                    Image(systemName: "trophy.fill").foregroundColor(c).frame(width: 36, height: 36)
                        .background(Circle().fill(c.opacity(0.16))).overlay(Circle().strokeBorder(c.opacity(0.7), lineWidth: 1.5))
                    VStack(alignment: .leading, spacing: 2) {
                        ClText(t.title, Cl.Roles.rowTitle, lines: 2)
                        ClText(t.message, Cl.Roles.caption, tone: .secondary, lines: 3)
                    }
                    Spacer(minLength: 0)
                }
                .padding(14)
                .background(Cl.Colors.deep, in: RoundedRectangle(cornerRadius: 16))
                .overlay(RoundedRectangle(cornerRadius: 16).strokeBorder(c.opacity(0.55)))
                .swipeAwayNotice { self.toast = nil }
                .padding(.horizontal, 14).padding(.top, 8)
                .transition(.move(edge: .top).combined(with: .opacity))
                .accessibilityElement(children: .combine)
                .onTapGesture { toast = nil }
            }
        }
        .allowsHitTesting(toast != nil)
        .task { await boot() }
        .onReceive(core.events) { e in
            switch e {
            case .ownDataChanged(let slot) where slot == "achievements": changed()
            case .connection: schedulePush(after: 3)
            default: break
            }
        }
        .onChange(of: callSignature) { _ in signalCall() }
        .task(id: callSignature.connected) {
            while callSignature.connected && !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 30_000_000_000)
                Core.shared.engine.achTick()
            }
        }
    }

    private struct CallSig: Equatable { var id: String?; var connected: Bool; var people: Int; var host: Bool }
    private var callSignature: CallSig {
        if case let .inCall(room, _, callId, source) = calls.state {
            var voice = false
            if case .voice = source { voice = true }
            return CallSig(id: callId, connected: room.phase == .connected, people: max(1, room.tiles.filter { !$0.isShare }.count), host: !voice && calls.startedByMe)
        }
        return CallSig(id: nil, connected: false, people: 0, host: false)
    }
    private func signalCall() {
        let s = callSignature
        Core.shared.engine.achSignalCall(callId: s.id, connected: s.connected, people: UInt32(s.people), isHost: s.host)
    }

    private func boot() async {
        let eng = Core.shared.engine
        // Adopt what the server already holds BEFORE the first evaluation: a new phone never announces old unlocks.
        await eng.achAdoptServer()
        if let me = (try? JSONSerialization.jsonObject(with: Data(try await eng.apiJson(method: "GET", path: "/auth/me", bodyJson: nil).utf8))) as? [String: Any] {
            let iso = ISO8601DateFormatter(); iso.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
            let plain = ISO8601DateFormatter()
            let created = (me["created_at"] as? String).flatMap { iso.date(from: $0) ?? plain.date(from: $0) }.map { Int64($0.timeIntervalSince1970 * 1000) }
            func has(_ k: String) -> Bool { if let s = me[k] as? String { return !s.isEmpty }; return me[k] != nil && !(me[k] is NSNull) }
            let custom = has("banner_url") || has("profile_theme") || has("avatar_decoration") || has("profile_effect")
            eng.achSetContext(createdMs: created, profileCustom: custom, tzOffsetMin: Int32(TimeZone.current.secondsFromGMT() / 60))
        }
        AchState.shared.reload()
        changed(push: false)
        schedulePush(after: 10)
    }

    private func changed(push: Bool = true) {
        AchState.shared.reload()
        let ids = Core.shared.engine.achTakeUnlocks()
        if !ids.isEmpty {
            LevelUp.shared.arm()
            let items = (AchState.shared.snap?["items"] as? [[String: Any]]) ?? []
            gather += items.filter { ids.contains($0["id"] as? String ?? "") }
            gatherTask?.cancel()
            gatherTask = Task {
                let wait = max(1.5, bootEnd.timeIntervalSinceNow)
                try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
                if Task.isCancelled { return }
                showToast()
            }
        }
        if push { schedulePush(after: 3) }
    }

    private func showToast() {
        let defs = gather; gather = []
        guard !defs.isEmpty else { return }
        let title = defs.count == 1 ? "Achievement unlocked: \(defs[0]["name"] as? String ?? "")" : "\(defs.count) achievements unlocked"
        let message = defs.count == 1 ? (defs[0]["description"] as? String ?? "") : defs.compactMap { $0["name"] as? String }.joined(separator: " · ")
        let best = defs.max { (tierRank[$0["tier"] as? String ?? ""] ?? 0) < (tierRank[$1["tier"] as? String ?? ""] ?? 0) }?["tier"] as? String ?? "bronze"
        seq += 1; let mine = seq
        withAnimation { toast = (title, message, best, mine) }
        Task { try? await Task.sleep(nanoseconds: 8_000_000_000); if toast?.seq == mine { withAnimation { toast = nil } } }
    }

    private func schedulePush(after s: Double) {
        pushTask?.cancel()
        pushTask = Task {
            try? await Task.sleep(nanoseconds: UInt64(s * 1_000_000_000))
            if Task.isCancelled { return }
            _ = await Core.shared.engine.achPushNow()
        }
    }
}

// MARK: page

/// A row in Settings → Activity & Style that pushes the full achievements page.
struct AchievementsEntry: View {
    @ObservedObject private var st = AchState.shared
    var body: some View {
        SdCard(title: "Achievements", info: "Counted on this phone and synced between your devices. Only the list you unlock is ever shared.") {
            Button { RootPageNav.shared.show("achievements") { AchievementsPage(onBack: { RootPageNav.shared.close() }) } } label: {
                SdRow(title: st.snap.map { "\($0["unlocked_count"] as? Int ?? 0) of \($0["total"] as? Int ?? 0) unlocked" } ?? "Achievements",
                      value: (st.snap?["eggs"] as? [String: Any]).map { "\($0["count"] as? Int ?? 0) of \($0["total"] as? Int ?? 0) easter eggs found" },
                      icon: .star, first: true) { ClIconView(icon: .chevronRight, size: 16, color: Cl.Colors.faint) }
            }.buttonStyle(.plain)
        }
        .onAppear { st.reload() }
    }
}

private enum AchFilter: Hashable { case unlocked, locked }

struct AchievementsPage: View {
    let onBack: () -> Void
    @ObservedObject private var st = AchState.shared
    @State private var level: [String: Any]?
    @State private var filter: AchFilter = .unlocked
    @State private var picked = false
    @State private var open: String?

    var body: some View {
        VStack(spacing: 0) {
            ClTopBar(title: "Achievements", subtitle: nil, onBack: onBack) { EmptyView() }
            if let s = st.snap, let items = s["items"] as? [[String: Any]] {
                let unlockedCount = s["unlocked_count"] as? Int ?? 0
                let unlocked = items.filter { $0["unlocked_month"] is String }.sorted {
                    let a = tierRank[$0["tier"] as? String ?? ""] ?? 0, b = tierRank[$1["tier"] as? String ?? ""] ?? 0
                    return a != b ? a > b : ($0["unlocked_month"] as? String ?? "") > ($1["unlocked_month"] as? String ?? "")
                }
                let locked = items.filter { !($0["unlocked_month"] is String) }.sorted { a, b in
                    let sa = a["secret"] as? Bool ?? false, sb = b["secret"] as? Bool ?? false
                    if sa != sb { return !sa }
                    let ta = a["starter"] as? Bool ?? false, tb = b["starter"] as? Bool ?? false
                    if ta != tb { return ta }
                    if sa { return false }
                    func frac(_ o: [String: Any]) -> Double { let t = o["target"] as? Double ?? 0; return t > 0 ? min(1, (o["current"] as? Double ?? 0) / t) : 0 }
                    return frac(a) > frac(b)
                }
                let list = filter == .unlocked ? unlocked : locked
                ScrollView {
                    VStack(alignment: .leading, spacing: 8) {
                        levelHeader(s)
                        eggsCard(s["eggs"] as? [String: Any] ?? [:])
                        ClSegmented(value: $filter, options: [ClOption(value: .unlocked, label: "Unlocked", count: unlockedCount), ClOption(value: .locked, label: "Locked", count: items.count - unlockedCount)]).padding(.top, 6)
                        if list.isEmpty {
                            ClText(filter == .unlocked ? "Nothing unlocked yet. Check Locked to see what to aim for." : "Every achievement is unlocked.", Cl.Roles.body, tone: .tertiary).padding(.vertical, 14)
                        }
                        ForEach(list.indices, id: \.self) { i in row(list[i]) }
                    }.padding(.horizontal, 14).padding(.vertical, 8).padding(.bottom, 28)
                }
                .onAppear { if !picked { filter = unlockedCount > 0 ? .unlocked : .locked; picked = true } }
            } else {
                ClText("Loading achievements…", Cl.Roles.body, tone: .tertiary).padding(20); Spacer()
            }
        }
        .background(Cl.Colors.abyss.ignoresSafeArea())
        .task { st.reload() }
        .task(id: st.snap?["unlocked_count"] as? Int) {
            if let me = try? await apiObj("GET", "/auth/me"), let p = me["profile_level"] as? [String: Any] { level = p }
        }
    }

    @ViewBuilder private func levelHeader(_ s: [String: Any]) -> some View {
        let estLevel = s["level"] as? Int ?? 0, estPoints = s["points"] as? Int ?? 0
        let lvl = level?["level"] as? Int ?? estLevel
        let points: Int? = (level?["points"] as? Int) ?? (Int(achLevelForPoints(points: UInt64(estPoints))) == lvl ? estPoints : nil)
        let p = (try? JSONSerialization.jsonObject(with: Data(levelProgressView(level: Int64(lvl), points: points.map(Int64.init)).utf8))) as? [String: Any] ?? [:]
        SdCard(title: "Level \(p["level"] as? Int ?? lvl)") {
            GeometryReader { g in ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.sink)
                RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(min(1, max(0, p["fraction"] as? Double ?? 0))))
            } }.frame(height: 6)
            ClText(p["line"] as? String ?? "", Cl.Roles.caption, tone: .secondary).padding(.top, 8)
        }
    }

    @ViewBuilder private func eggsCard(_ e: [String: Any]) -> some View {
        let count = e["count"] as? Int ?? 0, total = e["total"] as? Int ?? 0
        SdCard(title: "Easter eggs") {
            HStack(spacing: 10) {
                Image(systemName: "oval").foregroundColor(Cl.Colors.lume).frame(width: 36, height: 36)
                    .background(Circle().fill(Cl.Colors.lume.opacity(0.14))).overlay(Circle().strokeBorder(Cl.Colors.lume.opacity(0.55), lineWidth: 1.5))
                VStack(alignment: .leading, spacing: 2) {
                    ClText("\(count) of \(total) found", Cl.Roles.rowTitle)
                    let tier = e["tier_name"] as? String
                    let next = e["next_tier"] as? [String: Any]
                    let bits = [tier.map { "Egg hunter: \($0)" }, next.map { "\(($0["min"] as? Int ?? 0) - count) more for \($0["name"] as? String ?? "")" }].compactMap { $0 }
                    ClText(bits.isEmpty ? "Nothing found yet." : bits.joined(separator: " · "), Cl.Roles.caption, tone: .tertiary)
                }
            }
            GeometryReader { g in ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.sink)
                RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(total > 0 ? min(1, Double(count) / Double(total)) : 0))
            } }.frame(height: 6).padding(.top, 10)
        }
    }

    @ViewBuilder private func row(_ a: [String: Any]) -> some View {
        let id = a["id"] as? String ?? ""
        let month = a["unlocked_month"] as? String
        let on = month != nil
        let secret = (a["secret"] as? Bool ?? false) && !on
        let tier = a["tier"] as? String ?? "bronze"
        let c = on ? tierTint(tier) : Cl.Colors.faint
        let cur = a["current"] as? Double ?? 0, tgt = a["target"] as? Double ?? 0
        let frac = tgt > 0 ? min(1, cur / tgt) : 0
        let desktopOnly = a["desktop_only"] as? String
        Button { open = open == id ? nil : id } label: {
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 12) {
                    Image(systemName: secret ? "lock" : symbol(a["icon"] as? String ?? "")).foregroundColor(c).frame(width: 44, height: 44)
                        .background(Circle().fill(c.opacity(on ? 0.16 : 0.08))).overlay(Circle().strokeBorder(c.opacity(on ? 0.7 : 0.3), lineWidth: 1.5))
                    VStack(alignment: .leading, spacing: 2) {
                        ClText(secret ? "???" : (a["name"] as? String ?? ""), Cl.Roles.rowTitle, tone: on ? .body : .secondary, lines: 1)
                        let sub: String = on ? "\(tierLabel[tier] ?? "") · Unlocked \(monthLabel(month ?? ""))"
                            : secret ? "\(tierLabel[tier] ?? "") · Keep exploring"
                            : desktopOnly != nil ? "\(tierLabel[tier] ?? "") · Earn on desktop"
                            : "\(tierLabel[tier] ?? "") · \(fmtProgress(cur, tgt, a["unit"] as? String ?? ""))"
                        ClText(sub, Cl.Roles.caption, tone: .tertiary, lines: 1)
                    }
                    Spacer(minLength: 0)
                }
                if !on && !secret && desktopOnly == nil {
                    GeometryReader { g in ZStack(alignment: .leading) {
                        RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.sink)
                        RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(frac))
                    } }.frame(height: 5)
                }
                if open == id {
                    ClText(secret ? "It shows here once it is unlocked." : (a["description"] as? String ?? ""), Cl.Roles.body, tone: .secondary)
                    if let d = desktopOnly, !on {
                        ClText(d, Cl.Roles.caption, tone: .tertiary)
                        if cur > 0 { ClText("Synced progress: \(fmtProgress(cur, tgt, a["unit"] as? String ?? ""))", Cl.Roles.caption, tone: .accent) }
                    }
                } else if !secret {
                    ClText(a["description"] as? String ?? "", Cl.Roles.caption, tone: .tertiary, lines: 2)
                }
            }
            .padding(12)
            .background(Cl.Colors.surface, in: RoundedRectangle(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(on ? c.opacity(0.35) : Cl.Colors.border))
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(secret ? "Secret achievement" : (a["name"] as? String ?? "")), \(tierLabel[tier] ?? ""), \(on ? "unlocked" : "locked")")
    }
}
