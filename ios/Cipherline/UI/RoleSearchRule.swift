import Foundation

/// ROLE SEARCH (owner 2026-11-20, "if there's more than 10 then have a search", like PC). Desktop
/// rolePickerModel.ts: `ROLE_SEARCH_THRESHOLD = 10`, `rowCount > 10` shows the field, case-insensitive
/// substring on the name, placeholder "Search N roles", empty state "No roles match “q”". ONE rule for
/// every place roles are listed or picked. Pure (no UI): CipherlineLogicTests covers the boundary.
enum RoleSearchRule {
    /// Above this many roles a list / picker grows a search field.
    static let threshold = 10
    /// 10 or fewer → no search; 11+ → search.
    static func show(_ count: Int) -> Bool { count > threshold }
    /// Case-insensitive substring on the name; blank keeps all; `keep` stays in (picked roles never vanish).
    static func filter<T>(_ items: [T], _ query: String, name: (T) -> String, keep: (T) -> Bool = { _ in false }) -> [T] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if q.isEmpty { return items }
        return items.filter { keep($0) || name($0).lowercased().contains(q) }
    }
}
