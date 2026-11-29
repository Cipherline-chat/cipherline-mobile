import SwiftUI

// Level-up celebration (desktop utils/levelUp.ts + LevelUpHost) and level progress. iOS twin of
// Android ui/LevelUp.kt — WRITTEN BLIND. The core decides whether to celebrate; the app remembers the
// highest celebrated level per account.

@MainActor
final class LevelUp: ObservableObject {
    static let shared = LevelUp()
    @Published var card: [String: Any]?
    private var armed = false
    /// Something on THIS device just earned points (an unlock, an egg): the achievements lane calls this.
    func arm() { armed = true; Task { await refresh() } }
    func refresh() async {
        let eng = Core.shared.engine
        guard let uid = eng.userId(),
              let me = (try? JSONSerialization.jsonObject(with: Data(try await eng.apiJson(method: "GET", path: "/auth/me", bodyJson: nil).utf8))) as? [String: Any],
              let pl = me["profile_level"] as? [String: Any], let level = pl["level"] as? Int else { return }
        let key = "level_up_\(uid)"
        guard let d = (try? JSONSerialization.jsonObject(with: Data(levelUpDecide(recordJson: eng.setting(key: key), observed: Int64(level), armed: armed).utf8))) as? [String: Any] else { return }
        func rec(_ o: Any?) -> String? { (o as? [String: Any]).flatMap { try? JSONSerialization.data(withJSONObject: $0) }.map { String(decoding: $0, as: UTF8.self) } }
        switch d["kind"] as? String {
        case "adopt": try? eng.setSetting(key: key, value: rec(d["record"]))
        case "celebrate":
            guard card == nil else { return }
            armed = false; try? eng.setSetting(key: key, value: rec(d["record"]))
            let lvl = (d["level"] as? NSNumber)?.int64Value ?? Int64(level)
            let copy = levelUpCopy(level: lvl, variant: d["variant"] as? String ?? "short", points: (pl["points"] as? NSNumber)?.int64Value, nextPoints: (pl["next_level_points"] as? NSNumber)?.int64Value)
            var c = (try? JSONSerialization.jsonObject(with: Data(copy.utf8))) as? [String: Any] ?? [:]
            c["level"] = lvl; card = c
        default: break
        }
    }
}

struct LevelUpCelebration: View {
    let c: [String: Any]; let onDone: () -> Void
    @ClCelebrationReduced private var reduce
    @State private var intro: CGFloat = 0
    @State private var canContinue = false
    var body: some View { islandBody.clIsland() }   // app themes: a dark island (spec §4)
    @ViewBuilder private var islandBody: some View {
        ZStack {
            Color(red: 0x0B / 255, green: 0x0F / 255, blue: 0x1E / 255, opacity: 0.9).ignoresSafeArea()
            VStack(spacing: 10) {
                ZStack {
                    Circle().fill(RadialGradient(colors: [ClDark.Colors.lume.opacity(0.35), .clear], center: .center, startRadius: 0, endRadius: 75))
                    Circle().fill(ClDark.Colors.deep).overlay(Circle().strokeBorder(ClDark.Colors.lume, lineWidth: 2)).frame(width: 104, height: 104)
                    Text("\(c["level"] as? Int64 ?? 0)").font(.custom("Fredoka-SemiBold", size: 44)).foregroundColor(ClDark.Colors.lume)
                }.frame(width: 150, height: 150).scaleEffect(0.6 + 0.4 * intro).opacity(Double(intro))
                ClText(c["eyebrow"] as? String ?? "", Cl.Roles.sectionHeader, tone: .accent, uppercase: true)
                ClText(c["title"] as? String ?? "", Cl.Roles.display, align: .center)
                ClText(c["line"] as? String ?? "", Cl.Roles.body, tone: .secondary, align: .center)
                if let p = c["progress"] as? [String: Any] {
                    VStack(spacing: 6) {
                        GeometryReader { g in ZStack(alignment: .leading) {
                            RoundedRectangle(cornerRadius: 3).fill(ClDark.Colors.sink)
                            RoundedRectangle(cornerRadius: 3).fill(ClDark.Colors.lume).frame(width: g.size.width * CGFloat(min(1, max(0, p["fraction"] as? Double ?? 0))))
                        } }.frame(height: 6)
                        ClText(p["label"] as? String ?? "", Cl.Roles.caption, tone: .tertiary)
                    }.padding(.horizontal, 40).padding(.top, 6)
                }
                ClButton("Continue", size: .lg, enabled: canContinue, action: onDone).opacity(canContinue ? 1 : 0).padding(.top, 18)
            }.padding(28)
        }
        .accessibilityAddTraits(.isModal)
        .task {
            if reduce { intro = 1; canContinue = true; return }
            withAnimation(.easeOut(duration: c["variant"] as? String == "big" ? 0.9 : 0.45)) { intro = 1 }
            try? await Task.sleep(nanoseconds: c["variant"] as? String == "big" ? 1_400_000_000 : 600_000_000); canContinue = true
        }
    }
}

/// Level progress (desktop LevelProgress): for the profile / settings showcase.
struct LevelProgressCard: View {
    let level: Int; let points: Int?
    var body: some View {
        let p = (try? JSONSerialization.jsonObject(with: Data(levelProgressView(level: Int64(level), points: points.map(Int64.init)).utf8))) as? [String: Any] ?? [:]
        SdCard(title: "Level \(p["level"] as? Int ?? level)") {
            GeometryReader { g in ZStack(alignment: .leading) {
                RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.sink)
                RoundedRectangle(cornerRadius: 3).fill(Cl.Colors.lume).frame(width: g.size.width * CGFloat(min(1, max(0, p["fraction"] as? Double ?? 0))))
            } }.frame(height: 6)
            ClText(p["line"] as? String ?? "", Cl.Roles.caption, tone: .secondary).padding(.top, 8)
        }
    }
}

/// The signed-in account's own level (K2): `/auth/me` → profile_level, drawn as [LevelProgressCard].
struct OwnLevelProgress: View {
    @State private var lv: (Int, Int?)?
    var body: some View {
        Group { if let lv { LevelProgressCard(level: lv.0, points: lv.1) } }
            .task {
                if let me = try? await apiObj("GET", "/auth/me"), let p = me["profile_level"] as? [String: Any], let l = p["level"] as? Int { lv = (l, p["points"] as? Int) }
            }
    }
}
