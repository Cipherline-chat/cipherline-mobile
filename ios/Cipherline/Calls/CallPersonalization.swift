import SwiftUI

// Twin of Android calls/CallPersonalization.kt: other people's speaking-ring colour
// (`GET /v1/personalization?ids=`), validated and lifted to a readable luminance (desktop `resolveRingColor`).
// iOS: written blind — not compiled.

@MainActor final class CallPersonalization: ObservableObject {
    static let shared = CallPersonalization()
    static let defaultRing = "#22c55e"
    static let presets: [(String, String)] = [("Lume", "#25e0c8"), ("Green", "#4ade80"), ("Glow", "#ffc94d"), ("Flash", "#ff6b5e"), ("Rose", "#ff5c7a"), ("Mist", "#a7b3d4"), ("White", "#f4f7ff")]
    @Published private(set) var rings: [String: String?] = [:]
    private var asked: [String: Date] = [:]

    static func isRingHex(_ v: String?) -> Bool { v?.range(of: "^#[0-9a-f]{6}$", options: .regularExpression) != nil }
    private static func ch(_ h: String, _ i: Int) -> Double { let s = h.index(h.startIndex, offsetBy: i); return Double(Int(h[s..<h.index(s, offsetBy: 2)], radix: 16) ?? 0) }
    static func luminance(_ h: String) -> Double {
        func lin(_ i: Int) -> Double { let c = ch(h, i) / 255; return c <= 0.03928 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
        return 0.2126 * lin(1) + 0.7152 * lin(3) + 0.0722 * lin(5)
    }
    static func isReadable(_ h: String) -> Bool { isRingHex(h) && luminance(h) >= 0.15 }
    static func resolve(_ hex: String?) -> Color {
        guard let hex, isRingHex(hex) else { return Color(hexLoose: defaultRing) }
        var h = hex
        if luminance(h) < 0.15 {
            var t = 0.05
            while t < 1 {
                func m(_ i: Int) -> Int { Int((ch(hex, i) + (255 - ch(hex, i)) * t).rounded()) }
                let c = String(format: "#%02x%02x%02x", m(1), m(3), m(5))
                if luminance(c) >= 0.15 { h = c; break }
                t += 0.05
            }
            if luminance(h) < 0.15 { h = "#ffffff" }
        }
        return Color(hexLoose: h)
    }
    func ring(_ id: String) -> Color { Self.resolve(rings[id] ?? nil) }

    // ── the ONE store (desktop callPersonalizationStore): ring + entrance sound, one batched read, own saves ──
    struct Entry: Equatable { var ring: String?; var sound: String? }
    @Published private(set) var entries: [String: Entry] = [:]
    private var fetched: [String: Date] = [:]
    private var inFlight = Set<String>()
    func entry(_ id: String) -> Entry { entries[id] ?? Entry(ring: nil, sound: nil) }
    private static func isSound(_ v: String?) -> Bool {
        guard let v else { return false }
        return v.range(of: "^custom:[0-9a-f]{32}$", options: .regularExpression) != nil || ["bubble-pop", "sonar-ping", "tide-chime", "glass-drop", "kelp-pluck", "wave-swell", "deep-bell", "coral-arp", "lantern-twinkle", "soft-knock"].contains(v)
    }
    private func fetch(_ ids: [String]) async throws -> [String: Any] {
        let raw = try await Core.shared.engine.apiJson(method: "GET", path: "/personalization?ids=" + ids.joined(separator: ","), bodyJson: nil)
        return (try JSONSerialization.jsonObject(with: Data(raw.utf8)) as? [String: Any]) ?? [:]
    }
    private func apply(_ j: [String: Any], _ ids: [String]) {
        for id in ids {
            let o = j[id] as? [String: Any]
            let r = (o?["ring_color"] as? String).flatMap { Self.isRingHex($0) ? $0 : nil }
            let sd = (o?["entrance_sound"] as? String).flatMap { Self.isSound($0) ? $0 : nil }
            entries[id] = Entry(ring: r, sound: sd); rings[id] = r; fetched[id] = Date()
        }
    }
    /// Batched, 5-minute cache; every failure is silent (cosmetic).
    func request(_ ids: [String]) async {
        let now = Date()
        let need = Array(Set(ids.filter { !$0.isEmpty && !inFlight.contains($0) && now.timeIntervalSince(fetched[$0] ?? .distantPast) > 300 })).prefix(50)
        guard !need.isEmpty else { return }
        need.forEach { inFlight.insert($0) }
        defer { need.forEach { inFlight.remove($0) } }
        if let j = try? await fetch(Array(need)) { apply(j, Array(need)) }
    }
    /// The joiner's CURRENT choice; a failed read THROWS so "unknown" is never mistaken for "no sound".
    func readStrict(_ id: String, maxAge: TimeInterval = 30) async throws -> Entry {
        if Date().timeIntervalSince(fetched[id] ?? .distantPast) > maxAge { apply(try await fetch([id]), [id]) }
        return entry(id)
    }
    func setOwnLocal(_ id: String, ring: String?, sound: String?) { entries[id] = Entry(ring: ring, sound: sound); rings[id] = ring; fetched[id] = Date() }
    func invalidate(_ id: String) { fetched[id] = nil }
    /// Own save: optimistic, rolled back (and rethrown) on failure.
    func saveOwn(_ me: String, ring: String?? = nil, sound: String?? = nil) async throws {
        let before = entry(me); var e = before; var patch: [String: Any] = [:]
        if let r = ring { e.ring = r; patch["ring_color"] = r as Any? ?? NSNull() }
        if let sd = sound { e.sound = sd; patch["entrance_sound"] = sd as Any? ?? NSNull() }
        entries[me] = e; rings[me] = e.ring
        do { _ = try await apiObj("PATCH", "/me/personalization", patch); fetched[me] = Date() }
        catch { entries[me] = before; rings[me] = before.ring; throw error }
    }
}
