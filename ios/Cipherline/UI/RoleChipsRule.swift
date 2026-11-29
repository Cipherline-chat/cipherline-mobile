import Foundation

/// Desktop `memberRoleChips` (Server settings > Members): the roles a member holds, highest position first (the sort is stable, so equal
/// positions keep list order), at most `max` shown with the rest counted. Pure and generic so the logic tests need no generated bindings;
/// the phones' role list already leaves @everyone out. Twin of Android `RoleChips.kt`.
enum RoleChipsRule {
    static func chips<R>(_ roles: [R], roleIds: [String], max: Int, id: (R) -> String, position: (R) -> Int64) -> (shown: [R], more: Int) {
        if roleIds.isEmpty { return ([], 0) }
        let ids = Set(roleIds)
        // Swift's sort is not guaranteed stable: order by (position desc, original index) so a tie keeps list order.
        let held = roles.enumerated().filter { ids.contains(id($0.element)) }
            .sorted { position($0.element) != position($1.element) ? position($0.element) > position($1.element) : $0.offset < $1.offset }
            .map(\.element)
        let n = Swift.max(0, max)
        return (Array(held.prefix(n)), Swift.max(0, held.count - n))
    }
}
