import Foundation

/// Pure rule (logic-tested): does a role-coloured name draw as a gradient? Desktop `roleNameStyle`: only with BOTH colours,
/// different after the readable step, and never on a high-contrast theme (the solid primary is the accessible fallback).
enum RoleGradientRule {
    static let highContrastNameMin = 8.0
    static func usesGradient(highContrast: Bool, nameMinContrast: Double, primary: String?, secondary: String?) -> Bool {
        guard let p = primary?.lowercased(), let s = secondary?.lowercased(), !p.isEmpty, !s.isEmpty else { return false }
        if highContrast || nameMinContrast >= highContrastNameMin { return false }
        return p != s
    }
}

/// The slowmode countdown's VoiceOver words ("23 seconds", "1 minute 5 seconds") — pure, logic-tested.
enum SlowmodeSpeech {
    static func words(ms: UInt64) -> String {
        let total = Int((ms + 999) / 1000)
        let h = total / 3600, m = (total % 3600) / 60, s = total % 60
        var parts: [String] = []
        if h > 0 { parts.append("\(h) hour\(h == 1 ? "" : "s")") }
        if m > 0 { parts.append("\(m) minute\(m == 1 ? "" : "s")") }
        if s > 0 || parts.isEmpty { parts.append("\(s) second\(s == 1 ? "" : "s")") }
        return parts.joined(separator: " ")
    }
}
