import Foundation

/// Pure rules of the server column's first read (iPhone speed lane D); no engine, so the logic tests compile it alone.
enum ServerOpenPlan {
    /// A read this recent is not repeated when the column opens (the events keep the open column current).
    static let freshSeconds: TimeInterval = 3
    static func isFresh(at: TimeInterval, now: TimeInterval) -> Bool { now - at >= 0 && now - at < freshSeconds }

    /// Prefetch order: the selected server first, then the rest in rail order.
    static func order(_ ids: [String], selected: String?) -> [String] {
        guard let s = selected, let i = ids.firstIndex(of: s) else { return ids }
        return [s] + ids.enumerated().filter { $0.offset != i }.map(\.element)
    }

    // The collapsed-category setting (desktop `cipherline_category_collapsed_*`), shared by the column and the prefetch.
    static let callsKey = "\u{0}calls"
    static func collapseKey(_ sid: String) -> String { "cat_collapsed.\(sid)" }
    static func parseCollapsed(_ raw: String?) -> Set<String> {
        Set((raw ?? "").split(separator: ",").map { $0 == "@calls" ? callsKey : String($0) })
    }
    static func encodeCollapsed(_ v: Set<String>) -> String? {
        let joined = v.map { $0 == callsKey ? "@calls" : $0 }.sorted().joined(separator: ",")
        return joined.isEmpty ? nil : joined
    }
}
