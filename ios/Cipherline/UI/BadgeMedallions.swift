import SwiftUI

// ── Profile badges as small medallions (ui-3 #1, owner 2026-11-17) ───────────────────────────
//
// Twin of android ui/BadgeMedallions.kt. Desktop `ProfileBadgeRow` / `ProfileBadgeStrip`: every badge
// is the same round medallion (tinted fill, hairline rim, centred glyph) — the level ring, Pro, an
// admin badge, the egg-hunter badge with its count bubble. No labels on the row; a tap opens a small
// themed popover with the name and one line about it (desktop's tooltip / popover). The level opens
// Achievements when `onLevel` is given. WRITTEN BLIND (not compiled on this box).

/// How many hidden easter eggs exist (core `achievements::eggs::EGG_IDS`, desktop `EGG_IDS`).
private let eggTotal = 57

private struct BadgeInfo { let title: String; let lines: [String]; var faint: String? = nil; var progress: Double? = nil }

private func proLine(_ proSince: String?) -> String {
    guard let s = proSince, s.count >= 7, let y = Int(s.prefix(4)), let m = Int(s.dropFirst(5).prefix(2)), (1...12).contains(m) else { return "Supports Cipherline with Pro." }
    var utc = Calendar(identifier: .gregorian); utc.timeZone = TimeZone(identifier: "UTC")!
    let now = utc.dateComponents([.year, .month], from: Date())
    let months = max(0, ((now.year ?? y) - y) * 12 + ((now.month ?? m) - m))
    func plural(_ n: Int, _ w: String) -> String { "\(n) \(w)\(n == 1 ? "" : "s")" }
    let dur = months < 1 ? "less than a month" : months < 12 ? plural(months, "month") : months % 12 == 0 ? plural(months / 12, "year") : "\(plural(months / 12, "year")), \(plural(months % 12, "month"))"
    let f = DateFormatter(); f.dateFormat = "LLLL yyyy"; f.timeZone = utc.timeZone
    let label = utc.date(from: DateComponents(year: y, month: m, day: 1)).map { f.string(from: $0) } ?? s
    return "Pro since \(label), \(dur)."
}

private func badgeInfo(_ b: [String: Any]) -> BadgeInfo {
    let id = (b["badge_id"] as? String) ?? ""
    let icon = (b["icon"] as? String) ?? ""
    let label = (b["label"] as? String) ?? ""
    if icon.hasPrefix("egg-tier-") || id == "egg-hunter" {
        let n = min((b["count"] as? Int) ?? 0, eggTotal)
        return BadgeInfo(title: label.isEmpty ? "Egg hunter" : label, lines: ["Found \(n) of \(eggTotal) hidden easter eggs."], faint: "Where they are stays a secret.", progress: Double(n) / Double(eggTotal))
    }
    // Founder (wire id stays 'early-adopter'): no number is ever shown.
    if id == "early-adopter" { return BadgeInfo(title: "Founder", lines: ["One of Cipherline's first 10,000 subscribers."], faint: "A permanent badge.") }
    return BadgeInfo(title: label, lines: ["A badge from the Cipherline team."])
}

/// The profile's badge row as medallions: level, Pro, legacy text badges (`plain`), admin / egg badges (`rich`).
struct BadgeMedallionRow: View {
    let level: Int?
    let isPro: Bool
    let proSince: String?
    var plain: [String] = []
    var rich: [[String: Any]] = []
    var onLevel: (() -> Void)? = nil
    var size: CGFloat = 26
    var hit: CGFloat = 40

    @Environment(\.clIsland) private var island   // profile cards are dark islands: paint Dark there, the theme elsewhere
    var body: some View {
        let T = ClTheme.here(island: island).tokens
        if (level ?? 0) > 0 || isPro || !plain.isEmpty || !rich.isEmpty {
            WrapLayout(spacing: 0) {
                if let l = level, l > 0 {
                    let label = l >= maxLevel ? "Profile level \(l) (max)" : "Profile level \(l) of \(maxLevel)"
                    Medallion(label: onLevel != nil ? "\(label). Shows achievement progress" : label, size: size, hit: hit, color: T.colorsLume,
                              info: onLevel == nil ? BadgeInfo(title: label, lines: ["Earned by using Cipherline: messages, calls, friends and more."]) : nil, onActivate: onLevel) {
                        LevelRing(level: l, size: size)
                    }
                }
                if isPro {
                    Medallion(label: "Cipherline Pro", size: size, hit: hit, color: T.colorsGlow, info: BadgeInfo(title: "Cipherline Pro", lines: [proLine(proSince)])) {
                        Image(systemName: "crown.fill").font(.system(size: size * 0.46, weight: .semibold)).foregroundStyle(T.colorsGlow)
                    }
                }
                ForEach(Array(plain.enumerated()), id: \.offset) { _, t in
                    Medallion(label: t, size: size, hit: hit, color: T.colorsLume, info: BadgeInfo(title: t, lines: ["A badge from the Cipherline team."])) {
                        Image(systemName: "seal.fill").font(.system(size: size * 0.46, weight: .semibold)).foregroundStyle(T.colorsLume)
                    }
                }
                ForEach(Array(rich.enumerated()), id: \.offset) { _, b in
                    let c = badgeColor(b["color"] as? String)
                    let icon = (b["icon"] as? String) ?? ""
                    let egg = icon.hasPrefix("egg-tier-") || (b["badge_id"] as? String) == "egg-hunter"
                    Medallion(label: (b["label"] as? String) ?? "Badge", size: size, hit: hit, color: c, info: badgeInfo(b), bubble: egg ? (b["count"] as? Int) : nil) {
                        Image(systemName: egg ? "oval.portrait.fill" : (sfIcon[icon] ?? "seal.fill")).font(.system(size: size * 0.46, weight: .semibold)).foregroundStyle(c)
                    }
                }
            }
        }
    }
}

/// Desktop `LevelMedallion`: the number inside a ring that is level / maxLevel full.
private struct LevelRing: View {
    let level: Int; let size: CGFloat
    @Environment(\.clIsland) private var island   // profile cards are dark islands: paint Dark there, the theme elsewhere
    var body: some View {
        let T = ClTheme.here(island: island).tokens
        ZStack {
            Circle().stroke(T.colorsBorder, lineWidth: 2)
            Circle().trim(from: 0, to: CGFloat(min(max(level, 0), maxLevel)) / CGFloat(maxLevel))
                .stroke(T.colorsLume, style: StrokeStyle(lineWidth: 2, lineCap: .round)).rotationEffect(.degrees(-90))
            Text("\(level)").font(.system(size: size * 0.42, weight: .bold)).foregroundStyle(T.colorsText)
        }.padding(2).frame(width: size, height: size)
    }
}

private struct Medallion<Glyph: View>: View {
    let label: String; let size: CGFloat; let hit: CGFloat; let color: Color
    let info: BadgeInfo?
    var bubble: Int? = nil
    var onActivate: (() -> Void)? = nil
    @ViewBuilder let glyph: () -> Glyph
    @Environment(\.clIsland) private var island   // profile cards are dark islands: paint Dark there, the theme elsewhere
    @State private var open = false
    var body: some View {
        let T = ClTheme.here(island: island).tokens
        Button { if let onActivate { onActivate() } else { open.toggle() } } label: {
            ZStack {
                Circle().fill(color.opacity(0.16)).overlay(Circle().stroke(color.opacity(0.38), lineWidth: 1)).frame(width: size, height: size)
                glyph()
                if let bubble {
                    Text("\(bubble)").font(.system(size: 9, weight: .semibold)).foregroundStyle(T.colorsMuted)
                        .padding(.horizontal, 4).background(T.colorsDeep, in: Capsule()).overlay(Capsule().stroke(color.opacity(0.5), lineWidth: 1))
                        .offset(x: size * 0.36, y: size * 0.32)
                }
            }.frame(width: hit, height: hit).contentShape(Circle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .popover(isPresented: $open) { if let info { BadgePopoverBody(info: info).modifier(BadgeCompactPopover()) } }
    }
}

/// The house popup surface (deep, 1 pt border hairline, 14 pt corners).
private struct BadgePopoverBody: View {
    @Environment(\.clIsland) private var island   // profile cards are dark islands: paint Dark there, the theme elsewhere
    let info: BadgeInfo
    var body: some View {
        let T = ClTheme.here(island: island).tokens
        VStack(alignment: .leading, spacing: 4) {
            ClText(info.title, Cl.Roles.rowTitle)
            ForEach(info.lines, id: \.self) { ClText($0, Cl.Roles.bodySm, tone: .secondary) }
            if let p = info.progress {
                GeometryReader { g in ZStack(alignment: .leading) { Capsule().fill(T.colorsBorder); Capsule().fill(T.colorsLume).frame(width: g.size.width * min(1, max(0, p))) } }.frame(height: 4).padding(.vertical, 4)
            }
            if let f = info.faint { ClText(f, Cl.Roles.caption, tone: .tertiary) }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(width: 232, alignment: .leading)
        .padding(.horizontal, 14).padding(.vertical, 12)
        .background(T.colorsDeep, in: RoundedRectangle(cornerRadius: 14))
        .overlay(RoundedRectangle(cornerRadius: 14).stroke(T.colorsBorder, lineWidth: 1))
    }
}

private struct BadgeCompactPopover: ViewModifier {
    @Environment(\.clIsland) private var island   // profile cards are dark islands: paint Dark there, the theme elsewhere
    func body(content: Content) -> some View {
        if #available(iOS 16.4, *) { content.presentationCompactAdaptation(.popover).presentationBackground(ClTheme.here(island: island).tokens.colorsDeep) }
        else { content.presentationDetents([.height(170)]) }
    }
}

/// ui-3 #7: the DM header's chat-info button is a person (lucide `user`), not an (i). Absolute M/L/C/Z only.
let dmPersonIcon = ClIcon(paths: [
    .init(d: "M19 21L19 19C19 16.791 17.209 15 15 15L9 15C6.791 15 5 16.791 5 19L5 21", fill: false, stroke: true),
    .init(d: "M16 7C16 9.209 14.209 11 12 11C9.791 11 8 9.209 8 7C8 4.791 9.791 3 12 3C14.209 3 16 4.791 16 7Z", fill: false, stroke: true),
])
