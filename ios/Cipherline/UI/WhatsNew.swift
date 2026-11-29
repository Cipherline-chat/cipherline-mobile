import SwiftUI

/// ACC-098 / SOC-103 — desktop's "What's new in X" decision, ported from `utils/whatsNew.ts` (same as
/// `android/.../ui/WhatsNew.kt`). Written blind (no Mac): notes live in `Resources/whats-new.json` (copy of the Android asset;
/// add it to project.yml resources). The sheet host is not wired into the iOS root yet; see the hand-off.
enum WhatsNew {
    struct Notes: Identifiable { var id: String { version }; let version: String; let date: String?; let items: [String] }
    enum Decision { case none, record, show(Notes) }

    private static let version = try! NSRegularExpression(pattern: #"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$"#)
    private static func parts(_ v: String) -> [String]? {
        let r = NSRange(v.startIndex..., in: v)
        guard let m = version.firstMatch(in: v, range: r) else { return nil }
        return (1..<m.numberOfRanges).map { i in Range(m.range(at: i), in: v).map { String(v[$0]) } ?? "" }
    }
    static func compare(_ a: String, _ b: String) -> Int? {
        guard let x = parts(a), let y = parts(b) else { return nil }
        for i in 0..<3 { let d = (Int(x[i]) ?? 0) - (Int(y[i]) ?? 0); if d != 0 { return d < 0 ? -1 : 1 } }
        let pa = x[3], pb = y[3]
        if pa.isEmpty && pb.isEmpty { return 0 }
        if pa.isEmpty { return 1 }
        if pb.isEmpty { return -1 }
        let ia = pa.split(separator: "."), ib = pb.split(separator: ".")
        for i in 0..<max(ia.count, ib.count) {
            if i >= ia.count { return -1 }
            if i >= ib.count { return 1 }
            let na = Int(ia[i]), nb = Int(ib[i])
            if let na, let nb { if na != nb { return na < nb ? -1 : 1 } }
            else if (na == nil) != (nb == nil) { return na != nil ? -1 : 1 }
            else if ia[i] != ib[i] { return ia[i] < ib[i] ? -1 : 1 }
        }
        return 0
    }
    static func decide(current: String, lastSeen: String?, releases: [String: Notes]) -> Decision {
        guard parts(current) != nil else { return .none }
        guard let last = lastSeen, parts(last) != nil else { return .record }
        if last == current { return .none }
        let renumbered = last.hasPrefix("1.") && current.range(of: #"^0\.[1-9]"#, options: .regularExpression) != nil
        let order = compare(current, last)
        if !renumbered && (order == nil || order! <= 0) { return .record }
        if let n = releases[current], !n.items.isEmpty { return .show(n) }
        return .record
    }
}

extension WhatsNew {
    static func load() -> [String: Notes] {
        guard let url = Bundle.main.url(forResource: "whats-new", withExtension: "json"), let d = try? Data(contentsOf: url),
              let root = (try? JSONSerialization.jsonObject(with: d)) as? [String: Any], let rel = root["releases"] as? [String: [String: Any]] else { return [:] }
        return rel.reduce(into: [:]) { out, kv in out[kv.key] = Notes(version: kv.key, date: kv.value["date"] as? String, items: kv.value["items"] as? [String] ?? []) }
    }
    static var current: String { Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "" }
    /// Auto-show on the first launch after an update (never on a fresh install, never twice): returns the notes to show, recording the version first.
    @MainActor static func autoNotes() -> Notes? {
        guard let uid = Core.shared.me else { return nil }
        let key = "whats_new_seen_\(uid)"
        let d = decide(current: current, lastSeen: Core.shared.engine.setting(key: key), releases: load())
        switch d {
        case .none: return nil
        case .record: try? Core.shared.engine.setSetting(key: key, value: current); return nil
        case let .show(n): try? Core.shared.engine.setSetting(key: key, value: current); return n
        }
    }
}

/// The "What's new in X" sheet (desktop WhatsNewDialog; blind). Present with `.sheet(item:)`.
struct WhatsNewSheet: View {
    let notes: WhatsNew.Notes
    let onClose: () -> Void
    @Environment(\.openURL) private var openURL
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                ClIconView(icon: .star, size: 22, color: Cl.Colors.glow)
                VStack(alignment: .leading) { ClText("What’s new in \(notes.version)", Cl.Roles.modalTitle); if let d = notes.date { ClText("Released \(d)", Cl.Roles.caption, tone: .tertiary) } }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(notes.items, id: \.self) { item in
                        let parts = item.hasPrefix("**") ? item.dropFirst(2).components(separatedBy: "**") : []
                        VStack(alignment: .leading) {
                            if parts.count >= 2 { ClText(parts[0], Cl.Roles.rowTitle); ClText(parts[1...].joined(separator: "").trimmingCharacters(in: .whitespaces), Cl.Roles.body, tone: .secondary) }
                            else { ClText(item, Cl.Roles.body, tone: .secondary) }
                        }
                    }
                }
            }.frame(maxHeight: 360)
            HStack(spacing: 10) {
                ClButton("Full history", variant: .ghost, icon: .external) { openURL(URL(string: "https://cipherline.chat/changelog")!) }
                ClButton("Got it") { onClose() }
            }
        }
        .padding(20).background(Cl.Colors.deep.ignoresSafeArea())
    }
}
